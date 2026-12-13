#pragma once

#include <cstddef>
#include <cstdint>

// Copy this file to firmware/include/secrets.h (gitignored) and fill in your
// local Wi-Fi credentials and the shared auth_token configured in Bridge's
// ~/.config/ptt-m5-diktamen/config.toml.

namespace ptt::secrets {

struct WifiNetwork {
    const char* ssid;
    const char* password;
};

// Configure 1 to 3 known Wi-Fi networks (e.g. home Wi-Fi + mobile hotspot).
// Leave unused entries out or set ssid to "".
inline constexpr WifiNetwork kWifiNetworks[] = {
    {"YOUR_HOME_WIFI_SSID", "YOUR_HOME_WIFI_PASSWORD"},
    {"YOUR_HOTSPOT_SSID", "YOUR_HOTSPOT_PASSWORD"},
};

inline constexpr size_t kWifiNetworkCount =
    sizeof(kWifiNetworks) / sizeof(kWifiNetworks[0]);

// Must match auth_token in Bridge config.toml (sent as Authorization: Bearer <token>).
inline constexpr const char* kBridgeAuthToken = "replace-with-shared-secret-token";

// Optional fallback Bridge host (IPv4 or hostname) used when mDNS lookup times out
// after 3 seconds. Set to "" to rely on mDNS only.
inline constexpr const char* kFallbackBridgeHost = "";
inline constexpr uint16_t kFallbackBridgePort = 8765;

} // namespace ptt::secrets
