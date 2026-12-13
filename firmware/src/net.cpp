#include "net.h"

#include <Arduino.h>
#include <ESPmDNS.h>
#include <WiFi.h>

#include "config.h"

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
constexpr uint8_t kRediscoverAfterDisconnects = 3;

} // namespace

BridgeLink::BridgeLink(SessionController& controller,
                       PcmRingBuffer& ring,
                       SemaphoreHandle_t state_mutex)
    : controller_(controller),
      ring_(ring),
      state_mutex_(state_mutex),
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
        if (!ensure_wifi_connected()) {
            if (ws_configured_) {
                ws_.disconnect();
                ws_configured_ = false;
                needs_rediscovery_ = true;
                if (xSemaphoreTake(state_mutex_, portMAX_DELAY) == pdTRUE) {
                    controller_.on_bridge_disconnected(millis(), ring_);
                    xSemaphoreGive(state_mutex_);
                }
            }
            vTaskDelay(pdMS_TO_TICKS(250));
            continue;
        }

        if (needs_rediscovery_) {
            const uint32_t now_ms = millis();
            if (static_cast<int32_t>(now_ms - next_discovery_ms_) >= 0) {
                std::string host;
                uint16_t port = 0;
                if (discover_bridge(host, port)) {
                    connect_websocket(host, port);
                    needs_rediscovery_ = false;
                    disconnect_count_ = 0;
                } else {
                    next_discovery_ms_ = millis() + config::kWsReconnectIntervalMs;
                }
            }
            vTaskDelay(pdMS_TO_TICKS(50));
            continue;
        }

        ws_.loop();
        flush_outbound();
        vTaskDelay(1);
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
    const uint8_t status = wifi_multi_.run(5000);
    return status == WL_CONNECTED;
}

bool BridgeLink::discover_bridge(std::string& host_out, uint16_t& port_out) {
    const uint32_t start_ms = millis();
    if (mdns_started_) {
        Serial.println("[net] Querying mDNS _m5ptt._tcp.local.");
        while (static_cast<uint32_t>(millis() - start_ms) < config::kMdnsLookupTimeoutMs) {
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
            if (static_cast<uint32_t>(millis() - start_ms) >= config::kMdnsLookupTimeoutMs) {
                break;
            }
            vTaskDelay(pdMS_TO_TICKS(250));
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

void BridgeLink::handle_ws_event(WStype_t type, uint8_t* payload, size_t length) {
    switch (type) {
        case WStype_CONNECTED:
            Serial.println("[net] WebSocket connected; waiting for Bridge hello");
            disconnect_count_ = 0;
            break;

        case WStype_DISCONNECTED:
            Serial.println("[net] WebSocket disconnected");
            if (xSemaphoreTake(state_mutex_, portMAX_DELAY) == pdTRUE) {
                controller_.on_bridge_disconnected(millis(), ring_);
                xSemaphoreGive(state_mutex_);
            }
            ++disconnect_count_;
            if (disconnect_count_ >= kRediscoverAfterDisconnects) {
                ws_.disconnect();
                ws_configured_ = false;
                needs_rediscovery_ = true;
                next_discovery_ms_ = millis() + config::kWsReconnectIntervalMs;
                disconnect_count_ = 0;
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
            if (xSemaphoreTake(state_mutex_, portMAX_DELAY) == pdTRUE) {
                controller_.on_bridge_event(*event, millis());
                xSemaphoreGive(state_mutex_);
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
        if (xSemaphoreTake(state_mutex_, portMAX_DELAY) == pdTRUE) {
            action = controller_.next_outbound(millis(), ring_);
            xSemaphoreGive(state_mutex_);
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
            ws_.disconnect();
            break;
        }
    }
}

} // namespace ptt
