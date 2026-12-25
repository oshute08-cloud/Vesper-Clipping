#pragma once
#include <filesystem>
#include "replay_pipe.h"

// Turns converted pictures into H.264. The owner makes every call on the
// capture thread. `event` is signalled when `collect` has something to do.
class Encoder {
public:
    virtual ~Encoder() = default;
    virtual void open(ID3D11Device* device, Conversion& gpu, unsigned slots, unsigned level, int seconds,
                      unsigned resetInterval, const std::filesystem::path& dir, replay::Pipe* output,
                      unsigned bitrate) = 0;
    virtual HANDLE event() const = 0;
    virtual void collect() = 0;
    // Whether the picture at `index` can be written and encoded now.
    virtual bool available() = 0;
    virtual unsigned index() const = 0;
    virtual bool marked(Tick slot) const = 0;
    virtual void encode(Tick slot) = 0;
    virtual void finish(const std::filesystem::path& dir) = 0;
    virtual void report() const = 0;
    virtual unsigned close() noexcept = 0;
};
