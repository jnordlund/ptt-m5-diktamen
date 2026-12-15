#pragma once

#include <WebSocketsClient.h>
#include <WiFiMulti.h>
#include <esp_pm.h>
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
    // Blocks until the net task has saved the AP/Bridge to RTC memory and turned Wi-Fi off
    // (or timeout_ms passes). The task then parks for good; only esp_deep_sleep_start() follows.
    bool prepare_for_deep_sleep(uint32_t timeout_ms);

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
    // Holds WIFI_PS_NONE and blocks auto light sleep while true (Bridge mDNS discovery).
    void keep_radio_awake(bool awake);
    void apply_nudge(uint32_t now_ms);
    void resume_after_deep_sleep();
    void shut_down_for_deep_sleep();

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
    std::atomic<bool> nudge_{false};
    esp_pm_lock_handle_t discovery_pm_lock_ = nullptr;
    std::atomic<bool> deep_sleep_requested_{false};
    std::atomic<bool> deep_sleep_ready_{false};

    std::string auth_header_;
    std::string bridge_host_;
    uint16_t bridge_port_ = 0;
};

} // namespace ptt
