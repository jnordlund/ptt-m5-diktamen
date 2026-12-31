#include "net.h"

#include <Arduino.h>
#include <ESPmDNS.h>
#include <WiFi.h>
#include <esp_pm.h>
#include <esp_system.h>
#include <esp_wifi.h>

#include <cstring>

#include "config.h"
#include "mutex_guard.h"

#if __has_include("secrets.h")
#include "secrets.h"
#else
#warning "firmware/include/secrets.h not found; using secrets.example.h placeholders"
#include "secrets.example.h"
#endif

namespace ptt {

namespace {

constexpr uint32_t kNetTaskStackBytes = 8192;
constexpr UBaseType_t kNetTaskPriority = 2;
constexpr BaseType_t kNetCore = 0;
constexpr int kMaxBurstFramesPerTick = 8;
constexpr uint32_t kRediscoverAfterOfflineMs = config::kWsReconnectIntervalMs * 3;

// Survives deep sleep (RTC slow memory), so a wake can rejoin the last AP on its known
// channel/BSSID and reconnect straight to the last Bridge, skipping the scan and mDNS.
// Only an index into secrets::kWifiNetworks is kept, never the password.
struct RtcLinkCache {
    uint32_t magic;
    int8_t ap_index;
    int32_t channel;
    uint8_t bssid[6];
    char bridge_host[48];
    uint16_t bridge_port;
};
constexpr uint32_t kRtcLinkMagic = 0x50545431; // "PTT1"
RTC_DATA_ATTR RtcLinkCache g_rtc_link;

} // namespace

BridgeLink::BridgeLink(SessionController& controller,
                       PcmRingBuffer& ring,
                       SemaphoreHandle_t state_mutex)
    : controller_(controller),
      ring_(ring),
      state_mutex_(state_mutex),
      power_policy_(config::kWifiModemSleepGraceMs),
      discovery_backoff_(config::kWsReconnectIntervalMs, config::kRediscoveryBackoffMaxMs),
      wifi_backoff_(config::kWifiRetryInitialMs, config::kWifiRetryBackoffMaxMs),
      auth_header_(std::string("Authorization: Bearer ") + secrets::kBridgeAuthToken) {}

bool BridgeLink::start() {
    WiFi.mode(WIFI_STA);
    WiFi.setSleep(false);

    for (size_t i = 0; i < secrets::kWifiNetworkCount; ++i) {
        const auto& net = secrets::kWifiNetworks[i];
        if (net.ssid != nullptr && net.ssid[0] != '\0') {
            wifi_multi_.addAP(net.ssid, net.password != nullptr ? net.password : "");
        }
    }

    const BaseType_t created = xTaskCreatePinnedToCore(
        &BridgeLink::task_entry,
        "bridge_link",
        kNetTaskStackBytes,
        this,
        kNetTaskPriority,
        &task_handle_,
        kNetCore);

    return created == pdPASS;
}

void BridgeLink::task_entry(void* param) {
    auto* self = static_cast<BridgeLink*>(param);
    if (self != nullptr) {
        self->run_loop();
    }
    vTaskDelete(nullptr);
}

void BridgeLink::run_loop() {
    if (esp_reset_reason() == ESP_RST_DEEPSLEEP && g_rtc_link.magic == kRtcLinkMagic) {
        resume_after_deep_sleep();
    }
    while (true) {
        if (deep_sleep_requested_.load(std::memory_order_acquire)) {
            shut_down_for_deep_sleep();
            deep_sleep_ready_.store(true, std::memory_order_release);
            while (true) {
                vTaskDelay(portMAX_DELAY);
            }
        }
        apply_nudge(millis());
        if (WiFi.status() != WL_CONNECTED) {
            // Wake radio to WIFI_PS_NONE before blocking Wi-Fi reconnect scan.
            update_wifi_power_mode(false);
        }
        if (!ensure_wifi_connected()) {
            update_wifi_power_mode(false);
            if (ws_configured_) {
                ws_.disconnect();
                ws_configured_ = false;
                needs_rediscovery_ = true;
                tracking_disconnect_ = false;
                if (MutexGuard lock(state_mutex_); lock) {
                    controller_.on_bridge_disconnected(millis(), ring_);
                }
            }
            vTaskDelay(pdMS_TO_TICKS(250));
            continue;
        }

        if (needs_rediscovery_) {
            const uint32_t now_ms = millis();
            if (static_cast<int32_t>(now_ms - next_discovery_ms_) < 0) {
                // Between attempts the radio may doze (see update_wifi_power_mode()).
                update_wifi_power_mode(true);
            } else {
                std::string host;
                uint16_t port = 0;
                if (discover_bridge(host, port)) {
                    offline_.store(false, std::memory_order_release);
                    connect_websocket(host, port);
                    needs_rediscovery_ = false;
                } else {
                    offline_.store(true, std::memory_order_release);
                    next_discovery_ms_ = millis() + discovery_backoff_.next_delay_ms();
                }
            }
            vTaskDelay(pdMS_TO_TICKS(50));
            continue;
        }

        ws_.loop();

        // Links2004/WebSockets does not emit WStype_DISCONNECTED when TCP connect() fails,
        // so trigger mDNS rediscovery if the socket stays offline past kRediscoverAfterOfflineMs.
        if (ws_.isConnected()) {
            tracking_disconnect_ = false;
            offline_.store(false, std::memory_order_release);
        } else {
            const uint32_t now_ms = millis();
            if (!tracking_disconnect_) {
                if (MutexGuard lock(state_mutex_); lock) {
                    controller_.on_bridge_disconnected(now_ms, ring_);
                }
                tracking_disconnect_ = true;
                disconnected_since_ms_ = now_ms;
            } else if (static_cast<uint32_t>(now_ms - disconnected_since_ms_) >=
                       kRediscoverAfterOfflineMs) {
                Serial.println("[net] Bridge unreachable; re-running mDNS discovery");
                offline_.store(true, std::memory_order_release);
                trigger_rediscovery(now_ms);
                continue;
            }
        }

        update_wifi_power_mode(true);
        flush_outbound();
        vTaskDelay(pdMS_TO_TICKS(applied_power_mode_ == WifiPowerMode::MinModemSleep
                                     ? config::kWifiModemSleepIdleTickMs
                                     : config::kNetActiveTickMs));
    }
}

void BridgeLink::apply_nudge(uint32_t now_ms) {
    if (!nudge_.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    discovery_backoff_.reset();
    wifi_backoff_.reset();
    next_wifi_attempt_ms_ = now_ms;
    if (needs_rediscovery_) {
        next_discovery_ms_ = now_ms;
    }
}

bool BridgeLink::prepare_for_deep_sleep(uint32_t timeout_ms) {
    deep_sleep_requested_.store(true, std::memory_order_release);
    const uint32_t start_ms = millis();
    while (!deep_sleep_ready_.load(std::memory_order_acquire)) {
        if (static_cast<uint32_t>(millis() - start_ms) >= timeout_ms) {
            return false;
        }
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    return true;
}

void BridgeLink::shut_down_for_deep_sleep() {
    g_rtc_link.magic = 0;
    if (WiFi.status() == WL_CONNECTED) {
        const String ssid = WiFi.SSID();
        int8_t ap_index = -1;
        for (size_t i = 0; i < secrets::kWifiNetworkCount; ++i) {
            const char* candidate = secrets::kWifiNetworks[i].ssid;
            if (candidate != nullptr && ssid == candidate) {
                ap_index = static_cast<int8_t>(i);
                break;
            }
        }
        const uint8_t* bssid = WiFi.BSSID();
        if (ap_index >= 0 && bssid != nullptr) {
            g_rtc_link.ap_index = ap_index;
            g_rtc_link.channel = WiFi.channel();
            std::memcpy(g_rtc_link.bssid, bssid, sizeof(g_rtc_link.bssid));
            g_rtc_link.bridge_host[0] = '\0';
            g_rtc_link.bridge_port = 0;
            if (ws_configured_ && !needs_rediscovery_ && !bridge_host_.empty() &&
                bridge_host_.size() < sizeof(g_rtc_link.bridge_host)) {
                std::memcpy(g_rtc_link.bridge_host, bridge_host_.c_str(), bridge_host_.size() + 1);
                g_rtc_link.bridge_port = bridge_port_;
            }
            g_rtc_link.magic = kRtcLinkMagic;
        }
    }
    if (ws_configured_) {
        ws_.disconnect();
        ws_configured_ = false;
    }
    if (mdns_started_) {
        MDNS.end();
        mdns_started_ = false;
    }
    WiFi.disconnect(true);
    WiFi.mode(WIFI_OFF);
    Serial.printf("[net] Wi-Fi off for deep sleep (link cache %s)\n",
                  g_rtc_link.magic == kRtcLinkMagic ? "saved" : "empty");
}

void BridgeLink::resume_after_deep_sleep() {
    if (g_rtc_link.ap_index < 0 ||
        static_cast<size_t>(g_rtc_link.ap_index) >= secrets::kWifiNetworkCount) {
        return;
    }
    const auto& net = secrets::kWifiNetworks[g_rtc_link.ap_index];
    if (net.ssid == nullptr) {
        return;
    }
    // Rejoin the last AP on its known channel/BSSID: ~1 s instead of a multi-second scan.
    const uint32_t start_ms = millis();
    WiFi.begin(net.ssid, net.password != nullptr ? net.password : "", g_rtc_link.channel,
               g_rtc_link.bssid);
    while (WiFi.status() != WL_CONNECTED &&
           static_cast<uint32_t>(millis() - start_ms) < config::kFastReconnectTimeoutMs) {
        vTaskDelay(pdMS_TO_TICKS(20));
    }
    const bool joined = (WiFi.status() == WL_CONNECTED);
    Serial.printf("[net] Fast Wi-Fi rejoin after deep sleep %s after %u ms\n",
                  joined ? "ok" : "timed out; falling back to scan",
                  static_cast<unsigned>(millis() - start_ms));
    if (!joined) {
        WiFi.disconnect();
        return;
    }
    if (g_rtc_link.bridge_host[0] != '\0' && g_rtc_link.bridge_port != 0) {
        // Reconnect straight to the last Bridge; the usual offline window still falls back
        // to mDNS rediscovery if it moved.
        needs_rediscovery_ = false;
        connect_websocket(g_rtc_link.bridge_host, g_rtc_link.bridge_port);
    }
}

void BridgeLink::keep_radio_awake(bool awake) {
#if CONFIG_PM_ENABLE
    if (awake && discovery_pm_lock_ == nullptr &&
        esp_pm_lock_create(ESP_PM_NO_LIGHT_SLEEP, 0, "ptt_mdns", &discovery_pm_lock_) != ESP_OK) {
        discovery_pm_lock_ = nullptr;
    }
    if (discovery_pm_lock_ != nullptr) {
        if (awake) {
            esp_pm_lock_acquire(discovery_pm_lock_);
        } else {
            esp_pm_lock_release(discovery_pm_lock_);
        }
    }
#endif
    if (awake) {
        // Not "idle ready", so the policy returns Active (WIFI_PS_NONE) right away.
        update_wifi_power_mode(false);
    }
}

void BridgeLink::update_wifi_power_mode(bool wifi_connected) {
    bool idle_ready = false;
    if (wifi_connected) {
        const bool ws_connected = ws_.isConnected();
        if (MutexGuard lock(state_mutex_); lock) {
            // Bridge absent (rediscovery / reconnect backoff): nothing to stream, so let the
            // radio doze between retries instead of burning WIFI_PS_NONE indefinitely.
            idle_ready = controller_.is_buffered() ||
                         (ws_connected ? controller_.is_idle_for_power_save()
                                       : controller_.is_quiescent());
        }
    }

    const WifiPowerMode desired = power_policy_.evaluate(wifi_connected, idle_ready, millis());
    if (desired == applied_power_mode_) {
        return;
    }

    const wifi_ps_type_t ps_type =
        (desired == WifiPowerMode::MinModemSleep) ? WIFI_PS_MIN_MODEM : WIFI_PS_NONE;
    if (esp_wifi_set_ps(ps_type) == ESP_OK) {
        applied_power_mode_ = desired;
        Serial.printf("[net] Wi-Fi power mode -> %s\n",
                      desired == WifiPowerMode::MinModemSleep ? "WIFI_PS_MIN_MODEM"
                                                              : "WIFI_PS_NONE");
    }
}

bool BridgeLink::ensure_wifi_connected() {
    if (WiFi.status() != WL_CONNECTED) {
        mdns_started_ = false;
        // Back off between blocking scans so an out-of-range handset does not rescan every 250 ms.
        if (static_cast<int32_t>(millis() - next_wifi_attempt_ms_) < 0) {
            offline_.store(true, std::memory_order_release);
            return false;
        }
        const uint8_t status = wifi_multi_.run(5000);
        const bool connected = (status == WL_CONNECTED);
        offline_.store(!connected, std::memory_order_release);
        if (!connected) {
            next_wifi_attempt_ms_ = millis() + wifi_backoff_.next_delay_ms();
            return false;
        }
        wifi_backoff_.reset();
    }

    // Start the mDNS responder on every path that reaches WL_CONNECTED (including a fresh
    // WiFiMulti join), so the first Bridge discovery really queries mDNS instead of skipping
    // straight to the fallback host.
    if (!mdns_started_) {
        mdns_started_ = MDNS.begin("ptt-handset");
        Serial.printf("[net] Wi-Fi connected (%s), IP=%s, mDNS=%s\n",
                      WiFi.SSID().c_str(),
                      WiFi.localIP().toString().c_str(),
                      mdns_started_ ? "ok" : "failed");
    }
    return true;
}

bool BridgeLink::discover_bridge(std::string& host_out, uint16_t& port_out) {
    if (mdns_started_) {
        Serial.println("[net] Querying mDNS _m5ptt._tcp.local.");
        // The Bridge answers by multicast, which a dozing radio (modem/light sleep) tends to
        // miss. Keep it fully awake for the query; rediscovery only runs while the link is down.
        keep_radio_awake(true);
        // Single ESPmDNS queryService() call waits up to its built-in 3 s timeout.
        const int found = MDNS.queryService(config::kMdnsServiceName, config::kMdnsServiceProto);
        keep_radio_awake(false);
        if (found > 0) {
            const IPAddress ip = MDNS.address(0);
            const uint16_t port = MDNS.port(0);
            if (ip != IPAddress(0, 0, 0, 0) && port != 0) {
                host_out = ip.toString().c_str();
                port_out = port;
                Serial.printf("[net] Discovered Bridge via mDNS: %s:%u\n",
                              host_out.c_str(),
                              static_cast<unsigned>(port_out));
                return true;
            }
        }
    }

    if (secrets::kFallbackBridgeHost != nullptr && secrets::kFallbackBridgeHost[0] != '\0') {
        host_out = secrets::kFallbackBridgeHost;
        port_out = (secrets::kFallbackBridgePort != 0) ? secrets::kFallbackBridgePort
                                                       : config::kDefaultBridgePort;
        Serial.printf("[net] mDNS timeout; using fallback Bridge %s:%u\n",
                      host_out.c_str(),
                      static_cast<unsigned>(port_out));
        return true;
    }

    Serial.println("[net] Bridge not found via mDNS and no fallback host configured");
    return false;
}

void BridgeLink::connect_websocket(const std::string& host, uint16_t port) {
    if (ws_configured_) {
        ws_.disconnect();
    }
    bridge_host_ = host;
    bridge_port_ = port;
    tracking_disconnect_ = true;
    disconnected_since_ms_ = millis();

    ws_.onEvent([this](WStype_t type, uint8_t* payload, size_t length) {
        this->handle_ws_event(type, payload, length);
    });
    ws_.setExtraHeaders(auth_header_.c_str());
    ws_.setReconnectInterval(config::kWsReconnectIntervalMs);
    ws_.enableHeartbeat(config::kWsHeartbeatIntervalMs,
                        config::kWsHeartbeatTimeoutMs,
                        config::kWsHeartbeatDisconnectCount);
    // Pass empty subprotocol ("") so Bridge does not receive "Sec-WebSocket-Protocol: arduino".
    ws_.begin(bridge_host_.c_str(), bridge_port_, config::kBridgeWsPath, "");
    ws_configured_ = true;

    Serial.printf("[net] Connecting WebSocket ws://%s:%u%s\n",
                  bridge_host_.c_str(),
                  static_cast<unsigned>(bridge_port_),
                  config::kBridgeWsPath);
}

void BridgeLink::trigger_rediscovery(uint32_t now_ms) {
    ws_.disconnect();
    ws_configured_ = false;
    needs_rediscovery_ = true;
    tracking_disconnect_ = false;
    next_discovery_ms_ = now_ms + discovery_backoff_.next_delay_ms();
}

void BridgeLink::handle_ws_event(WStype_t type, uint8_t* payload, size_t length) {
    switch (type) {
        case WStype_CONNECTED:
            Serial.println("[net] WebSocket connected; waiting for Bridge hello");
            tracking_disconnect_ = false;
            discovery_backoff_.reset();
            break;

        case WStype_DISCONNECTED:
            Serial.println("[net] WebSocket disconnected");
            if (MutexGuard lock(state_mutex_); lock) {
                controller_.on_bridge_disconnected(millis(), ring_);
            }
            if (!tracking_disconnect_) {
                tracking_disconnect_ = true;
                disconnected_since_ms_ = millis();
            }
            break;

        case WStype_TEXT: {
            if (payload == nullptr || length == 0) {
                break;
            }
            const std::string raw(reinterpret_cast<const char*>(payload), length);
            const auto event = parse_bridge_message(raw);
            if (!event.has_value()) {
                Serial.printf("[net] Ignored unrecognized Bridge message: %s\n", raw.c_str());
                break;
            }
            if (event->type == BridgeEventType::Hello) {
                Serial.printf("[net] Bridge hello v=%u model=%s ready=%d\n",
                              static_cast<unsigned>(event->protocol_version),
                              event->model.c_str(),
                              event->ready ? 1 : 0);
            }
            if (MutexGuard lock(state_mutex_); lock) {
                controller_.on_bridge_event(*event, millis());
            }
            break;
        }

        case WStype_ERROR:
            Serial.println("[net] WebSocket error");
            break;

        default:
            break;
    }
}

void BridgeLink::flush_outbound() {
    if (!ws_.isConnected()) {
        return;
    }

    for (int i = 0; i < kMaxBurstFramesPerTick; ++i) {
        OutboundAction action{};
        if (MutexGuard lock(state_mutex_); lock) {
            action = controller_.next_outbound(millis(), ring_);
        }

        if (action.kind == OutboundKind::None) {
            break;
        }

        bool sent = false;
        if (action.kind == OutboundKind::Text) {
            sent = ws_.sendTXT(action.text.c_str(), action.text.size());
        } else if (action.kind == OutboundKind::Binary) {
            sent = ws_.sendBIN(action.binary.data(), action.binary.size());
        }

        if (!sent) {
            Serial.println("[net] WebSocket send failed; forcing reconnect");
            // Some failed connections do not emit WStype_DISCONNECTED. Reset the
            // cursor even in that case. A second notification is harmless.
            ws_.disconnect();
            if (MutexGuard lock(state_mutex_); lock) {
                controller_.on_bridge_disconnected(millis(), ring_);
            }
            break;
        }
    }
}

} // namespace ptt
