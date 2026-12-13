#pragma once

#include <freertos/FreeRTOS.h>
#include <freertos/semphr.h>

namespace ptt {

// Minimal RAII lock guard for FreeRTOS mutexes.
class MutexGuard {
public:
    explicit MutexGuard(SemaphoreHandle_t mutex)
        : mutex_(mutex),
          locked_(mutex != nullptr && xSemaphoreTake(mutex, portMAX_DELAY) == pdTRUE) {}

    ~MutexGuard() {
        if (locked_) {
            xSemaphoreGive(mutex_);
        }
    }

    MutexGuard(const MutexGuard&) = delete;
    MutexGuard& operator=(const MutexGuard&) = delete;

    explicit operator bool() const { return locked_; }

private:
    SemaphoreHandle_t mutex_;
    bool locked_;
};

} // namespace ptt
