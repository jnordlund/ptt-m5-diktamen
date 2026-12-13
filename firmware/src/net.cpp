#include "net.h"

#include <Arduino.h>
#include <ESPmDNS.h>
#include <WiFi.h>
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
      radio_sleep_policy_(config::kRadioSleepAfterIdleMs),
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
    while (true) {
        apply_nudge(millis());
        if (handle_radio_sleep()) {
            continue;
        }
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

        if (reconnect_ws_after_wake_) {
            reconnect_ws_after_wake_ = false;
            if (ws_configured_ && !needs_rediscovery_) {
                // Reconnect straight away instead of waiting out the library's retry interval.
                connect_websocket(bridge_host_, bridge_port_);
            }
        }

        if (needs_rediscovery_) {
            update_wifi_power_mode(true);
            const uint32_t now_ms = millis();
            if (static_cast<int32_t>(now_ms - next_discovery_ms_) >= 0) {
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
    radio_sleep_policy_.on_activity(now_ms);
    discovery_backoff_.reset();
    wifi_backoff_.reset();
    next_wifi_attempt_ms_ = now_ms;
    if (needs_rediscovery_) {
        next_discovery_ms_ = now_ms;
    }
}

bool BridgeLink::handle_radio_sleep() {
    bool quiescent = false;
    if (MutexGuard lock(state_mutex_); lock) {
        quiescent = controller_.is_quiescent();
    }
    const bool want_sleep = radio_sleep_policy_.should_sleep(quiescent, millis());
    if (want_sleep && !radio_asleep_) {
        enter_radio_sleep();
    } else if (!want_sleep && radio_asleep_) {
        exit_radio_sleep();
    }
    if (radio_asleep_) {
        vTaskDelay(pdMS_TO_TICKS(config::kRadioSleepPollMs));
        return true;
    }
    return false;
}

void BridgeLink::enter_radio_sleep() {
    Serial.printf("[net] No button activity for %u s; turning Wi-Fi off until next press\n",
                  static_cast<unsigned>(config::kRadioSleepAfterIdleMs / 1000U));
    if (WiFi.status() == WL_CONNECTED) {
        last_ssid_ = WiFi.SSID().c_str();
        last_psk_ = WiFi.psk().c_str();
        last_channel_ = WiFi.channel();
        const uint8_t* bssid = WiFi.BSSID();
        has_last_ap_ = (bssid != nullptr) && !last_ssid_.empty();
        if (has_last_ap_) {
            std::memcpy(last_bssid_, bssid, sizeof(last_bssid_));
        }
    }
    // Keep ws_configured_ so the socket reconnects straight to the same Bridge on wake,
    // skipping the mDNS lookup.
    if (ws_configured_) {
        ws_.disconnect();
    }
    if (mdns_started_) {
        MDNS.end();
        mdns_started_ = false;
    }
    WiFi.disconnect(true);
    WiFi.mode(WIFI_OFF);
    applied_power_mode_ = WifiPowerMode::Active;
    radio_asleep_ = true;
    // Show "Connecting" rather than red "Offline" if the screen wakes before the radio does.
    offline_.store(false, std::memory_order_release);
}

void BridgeLink::exit_radio_sleep() {
    Serial.println("[net] Button press; turning Wi-Fi back on");
    WiFi.mode(WIFI_STA);
    WiFi.setSleep(false);
    applied_power_mode_ = WifiPowerMode::Active;
    radio_asleep_ = false;
    tracking_disconnect_ = false; // start a fresh rediscovery window after reconnect
    reconnect_ws_after_wake_ = true;
    wifi_backoff_.reset();
    next_wifi_attempt_ms_ = millis();

    if (!has_last_ap_) {
        return; // ensure_wifi_connected() falls back to a WiFiMulti scan
    }
    // Rejoin the last AP on its known channel/BSSID: ~1 s instead of a multi-second scan.
    const uint32_t start_ms = millis();
    WiFi.begin(last_ssid_.c_str(), last_psk_.c_str(), last_channel_, last_bssid_);
    while (WiFi.status() != WL_CONNECTED &&
           static_cast<uint32_t>(millis() - start_ms) < config::kFastReconnectTimeoutMs) {
        vTaskDelay(pdMS_TO_TICKS(20));
    }
    const bool joined = (WiFi.status() == WL_CONNECTED);
    Serial.printf("[net] Fast Wi-Fi rejoin %s after %u ms\n",
                  joined ? "ok" : "timed out; falling back to scan",
                  static_cast<unsigned>(millis() - start_ms));
    if (!joined) {
        WiFi.disconnect();
    }
}

void BridgeLink::update_wifi_power_mode(bool wifi_connected) {
    bool idle_ready = false;
    if (wifi_connected) {
        const bool ws_connected = ws_.isConnected();
        if (MutexGuard lock(state_mutex_); lock) {
            // Bridge absent (rediscovery / reconnect backoff): nothing to stream, so let the
            // radio doze between retries instead of burning WIFI_PS_NONE indefinitely.
            idle_ready = ws_connected ? controller_.is_idle_for_power_save()
                                      : controller_.is_quiescent();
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
    if (WiFi.status() == WL_CONNECTED) {
        if (!mdns_started_) {
            mdns_started_ = MDNS.begin("ptt-handset");
            Serial.printf("[net] Wi-Fi connected (%s), IP=%s, mDNS=%s\n",
                          WiFi.SSID().c_str(),
                          WiFi.localIP().toString().c_str(),
                          mdns_started_ ? "ok" : "failed");
        }
        return true;
    }

    mdns_started_ = false;
    // Back off between blocking scans so an out-of-range handset does not rescan every 250 ms.
    if (static_cast<int32_t>(millis() - next_wifi_attempt_ms_) < 0) {
        offline_.store(true, std::memory_order_release);
        return false;
    }
    const uint8_t status = wifi_multi_.run(5000);
    const bool connected = (status == WL_CONNECTED);
    offline_.store(!connected, std::memory_order_release);
    if (connected) {
        wifi_backoff_.reset();
    } else {
        next_wifi_attempt_ms_ = millis() + wifi_backoff_.next_delay_ms();
    }
    return connected;
}

bool BridgeLink::discover_bridge(std::string& host_out, uint16_t& port_out) {
    if (mdns_started_) {
        Serial.println("[net] Querying mDNS _m5ptt._tcp.local.");
        // Single ESPmDNS queryService() call waits up to its built-in 3 s timeout.
        const int found = MDNS.queryService(config::kMdnsServiceName, config::kMdnsServiceProto);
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
            if (action.is_start) {
                if (MutexGuard lock(state_mutex_); lock) {
                    controller_.on_start_send_failed();
                }
            }
            ws_.disconnect();
            break;
        }
    }
}

} // namespace ptt
