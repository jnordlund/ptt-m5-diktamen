#pragma once

#include <WebSocketsClient.h>
#include <WiFiMulti.h>
#include <freertos/FreeRTOS.h>
#include <freertos/semphr.h>
#include <freertos/task.h>

#include <atomic>
#include <cstdint>
#include <string>

#include "pcm_ring_buffer.h"
#include "power_policy.h"
#include "session_controller.h"

namespace ptt {

// Runs exclusively on Core 0: owns Wi-Fi, mDNS lookup, and WebSocketsClient.
class BridgeLink {
public:
    BridgeLink(SessionController& controller,
               PcmRingBuffer& ring,
               SemaphoreHandle_t state_mutex);

    bool start();
    bool is_offline() const { return offline_.load(std::memory_order_acquire); }
    // Called from the main loop on user activity: skip any pending retry backoff so a
    // button press reconnects promptly even after a long offline period.
    void nudge() { nudge_.store(true, std::memory_order_release); }

private:
    static void task_entry(void* param);
    void run_loop();

    bool ensure_wifi_connected();
    bool discover_bridge(std::string& host_out, uint16_t& port_out);
    void connect_websocket(const std::string& host, uint16_t port);
    void trigger_rediscovery(uint32_t now_ms);
    void handle_ws_event(WStype_t type, uint8_t* payload, size_t length);
    void flush_outbound();
    void update_wifi_power_mode(bool wifi_connected);
    void apply_nudge(uint32_t now_ms);
    bool handle_radio_sleep();
    void enter_radio_sleep();
    void exit_radio_sleep();

    SessionController& controller_;
    PcmRingBuffer& ring_;
    SemaphoreHandle_t state_mutex_;

    WiFiMulti wifi_multi_;
    WebSocketsClient ws_;
    TaskHandle_t task_handle_ = nullptr;

    bool mdns_started_ = false;
    std::atomic<bool> offline_{false};
    bool ws_configured_ = false;
    bool needs_rediscovery_ = true;
    uint32_t next_discovery_ms_ = 0;
    uint32_t disconnected_since_ms_ = 0;
    bool tracking_disconnect_ = false;
    WifiPowerPolicy power_policy_;
    WifiPowerMode applied_power_mode_ = WifiPowerMode::Active;
    ReconnectBackoff discovery_backoff_;
    ReconnectBackoff wifi_backoff_;
    uint32_t next_wifi_attempt_ms_ = 0;
    RadioSleepPolicy radio_sleep_policy_;
    bool radio_asleep_ = false;
    bool reconnect_ws_after_wake_ = false;
    // Last joined AP, so waking from radio sleep can rejoin directly instead of scanning.
    std::string last_ssid_;
    std::string last_psk_;
    int32_t last_channel_ = 0;
    uint8_t last_bssid_[6] = {};
    bool has_last_ap_ = false;
    std::atomic<bool> nudge_{false};

    std::string auth_header_;
    std::string bridge_host_;
    uint16_t bridge_port_ = 0;
};

} // namespace ptt
