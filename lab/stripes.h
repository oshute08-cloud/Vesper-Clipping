#pragma once
#include <array>

// Diagnostics on the synthetic counter only. Read two narrow NV12 strips into
// an eight-entry staging ring. Never wait for a map in the capture loop.
class StripeReader {
    using Texture = winrt::com_ptr<ID3D11Texture2D>;
    struct Entry { Texture texture; Tick slot = -1; };
    struct Reading {
        Tick slot;
        std::array<unsigned char,20> stripe;
        std::array<unsigned char,18> bars;
    };
    winrt::com_ptr<ID3D11DeviceContext> context;
    std::array<Entry,8> ring;
    Texture geometry;
    std::vector<Reading> records;
    size_t index = 0;
    bool collect(Entry& entry) {
        if (entry.slot < 0) return true;
        D3D11_MAPPED_SUBRESOURCE data{};
        auto result = context->Map(entry.texture.get(), 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, &data);
        if (result == DXGI_ERROR_WAS_STILL_DRAWING) return false;
        winrt::check_hresult(result);
        const auto y = static_cast<const unsigned char*>(data.pData);
        Reading r{};
        r.slot = entry.slot;
        for (int i=0; i<20; ++i) r.stripe[i] = y[i*96+48];
        for (int i=0; i<6; ++i) {
            const int x = i*320+160;
            r.bars[i*3] = y[2*data.RowPitch+x];
            r.bars[i*3+1] = y[5*data.RowPitch+x];
            r.bars[i*3+2] = y[5*data.RowPitch+x+1];
        }
        context->Unmap(entry.texture.get(), 0);
        records.push_back(r);
        entry.slot = -1;
        return true;
    }
public:
    StripeReader(winrt::com_ptr<ID3D11Device> const& device, int seconds) {
        records.reserve(seconds*120);
        device->GetImmediateContext(context.put());
        D3D11_TEXTURE2D_DESC t{};
        t.Width = 1920;
        t.Height = 4;
        t.MipLevels = t.ArraySize = t.SampleDesc.Count = 1;
        t.Format = DXGI_FORMAT_NV12;
        t.Usage = D3D11_USAGE_STAGING;
        t.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        for (auto& entry : ring)
            winrt::check_hresult(device->CreateTexture2D(&t, nullptr, entry.texture.put()));
    }
    void enqueue(ID3D11Texture2D* output, Tick slot) {
        auto& entry = ring[index];
        if (!collect(entry)) return;
        const D3D11_BOX stripe{0,540,0,1920,542,1};
        const D3D11_BOX bars{0,270,0,1920,272,1};
        context->CopySubresourceRegion(entry.texture.get(), 0, 0, 0, 0, output, 0, &stripe);
        context->CopySubresourceRegion(entry.texture.get(), 0, 0, 2, 0, output, 0, &bars);
        entry.slot = slot;
        index = (index + 1) % ring.size();
    }
    void stageGeometry(winrt::com_ptr<ID3D11Device> const& device, ID3D11Texture2D* output) {
        // One final diagnostic frame, outside the deadline loop.
        D3D11_TEXTURE2D_DESC t{};
        output->GetDesc(&t);
        t.Usage = D3D11_USAGE_STAGING;
        t.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        t.BindFlags = 0;
        winrt::check_hresult(device->CreateTexture2D(&t, nullptr, geometry.put()));
        context->CopyResource(geometry.get(), output);
    }
    void write(const std::filesystem::path& dir) {
        // The batch completion event has already signalled.
        for (size_t i=0; i<ring.size(); ++i)
            if (!collect(ring[(index+i)%ring.size()])) throw std::runtime_error("Readback still busy");
        FILE* out = nullptr;
        if (_wfopen_s(&out, (dir/L"stripes.csv").c_str(), L"wx"))
            throw std::runtime_error("Cannot create stripe trace");
        fprintf(out, "slot,luma_hex,bars_yuv_hex\n");
        for (auto const& record : records) {
            fprintf(out, "%lld,", record.slot);
            for (unsigned byte : record.stripe) fprintf(out, "%02x", byte);
            fprintf(out, ",");
            for (unsigned byte : record.bars) fprintf(out, "%02x", byte);
            fprintf(out, "\n");
        }
        if (fclose(out)) throw std::runtime_error("Could not finalize stripe trace");
        if (geometry) {
            D3D11_MAPPED_SUBRESOURCE data{};
            winrt::check_hresult(context->Map(geometry.get(), 0, D3D11_MAP_READ, 0, &data));
            const auto base = static_cast<const unsigned char*>(data.pData);
            bool ok = !_wfopen_s(&out, (dir/L"geometry.nv12").c_str(), L"wbx");
            if (ok) {
                for (unsigned i=0; i<1080+540 && ok; ++i)
                    ok = fwrite(base + i*data.RowPitch, 1, 1920, out) == 1920;
                if (fclose(out)) ok = false;
            }
            context->Unmap(geometry.get(), 0);
            if (!ok) throw std::runtime_error("Cannot write diagnostic geometry frame");
        }
    }
};
