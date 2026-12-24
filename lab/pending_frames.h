#pragma once
#include <array>
#include <cstdint>
#include <optional>
#include <utility>

namespace replay {
// Bound continuous catch-up by elapsed time across every supported frame rate.
constexpr bool canCatchUp(int64_t lag, int64_t hz) {
    return lag >= 0 && lag*4 <= hz;
}
// Opening another source can take longer than an ordinary scheduler delay.
constexpr bool canCatchUpSwitch(int64_t lag, int64_t hz) {
    return lag >= 0 && lag <= hz;
}
struct Pending {
    int64_t stamp, acquired;
    size_t sample;
};
using Inputs = std::array<std::optional<Pending>,3>;

// Keep the previous texture for repeats. Prefer a vacant input, then
// replace the oldest candidate for the same deadline. If a future frame
// arrives early it must not displace the only frame eligible right now.
inline unsigned destination(const Inputs& inputs, int previous, bool future,
                            int64_t due, int64_t stampLimit) {
    unsigned best = previous == 0 ? 1u : 0u;
    auto rank = [&](unsigned i) {
        const auto& c = *inputs[i];
        const bool later = c.stamp > stampLimit || c.acquired > due;
        return std::pair{later != future, c.stamp};
    };
    for (unsigned i=0; i<inputs.size(); ++i) {
        if (static_cast<int>(i)==previous) continue;
        if (!inputs[i]) return i;
        if (rank(i)<rank(best)) best=i;
    }
    return best;
}
}
