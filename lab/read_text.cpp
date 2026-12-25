// Read text in raw 8-bit gray frames from stdin with the recogniser built into
// Windows. Nothing leaves this PC. One JSON line per frame goes to stdout.
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Globalization.h>
#include <winrt/Windows.Graphics.Imaging.h>
#include <winrt/Windows.Media.Ocr.h>
#include <winrt/Windows.Storage.Streams.h>
#include <cstdio>
#include <cstdlib>
#include <fcntl.h>
#include <io.h>
#include <string>

using namespace winrt;
using namespace Windows::Graphics::Imaging;
using namespace Windows::Media::Ocr;
using namespace Windows::Storage::Streams;

static std::string escaped(const std::string& text) {
    std::string out;
    char code[8];
    for (const unsigned char c : text) {
        if (c == '"' || c == '\\') { out += '\\'; out += char(c); }
        else if (c < 32) { std::snprintf(code,sizeof code,"\\u%04x",c); out += code; }
        else out += char(c);
    }
    return out;
}

int main(int argc, char** argv) {
    const int width = argc == 3 ? std::atoi(argv[1]) : 0;
    const int height = argc == 3 ? std::atoi(argv[2]) : 0;
    if (width < 40 || height < 40 || width > 4000 || height > 4000) {
        std::fputs("Usage: read_text width height\n",stderr);
        return 2;
    }
    try {
        init_apartment(apartment_type::multi_threaded);
        // Game HUDs are read in English first, then in whatever is installed.
        OcrEngine engine{nullptr};
        for (const wchar_t* tag : {L"en-US",L"en-GB"})
            if (!engine) engine = OcrEngine::TryCreateFromLanguage(Windows::Globalization::Language(tag));
        if (!engine) engine = OcrEngine::TryCreateFromUserProfileLanguages();
        if (!engine) {
            std::fputs("No text recognition language is installed\n",stderr);
            return 3;
        }
        _setmode(_fileno(stdin),_O_BINARY);
        _setmode(_fileno(stdout),_O_BINARY);
        const uint32_t bytes = uint32_t(width)*uint32_t(height);
        Buffer frame(bytes);
        frame.Length(bytes);
        for (;;) {
            const size_t got = std::fread(frame.data(),1,bytes,stdin);
            if (!got) return 0;
            if (got != bytes) return 4;
            const auto bitmap = SoftwareBitmap::CreateCopyFromBuffer(frame,BitmapPixelFormat::Gray8,width,height);
            const auto result = engine.RecognizeAsync(bitmap).get();
            std::string line = "[";
            for (const auto& row : result.Lines()) {
                for (const auto& word : row.Words()) {
                    const auto r = word.BoundingRect();
                    char box[80];
                    std::snprintf(box,sizeof box,"%s[%d,%d,%d,%d,\"",line.size() > 1 ? "," : "",
                                  int(r.X),int(r.Y),int(r.Width),int(r.Height));
                    line += box+escaped(to_string(word.Text()))+"\"]";
                }
            }
            line += "]\n";
            std::fwrite(line.data(),1,line.size(),stdout);
            std::fflush(stdout);
        }
    } catch (const hresult_error& error) {
        std::fprintf(stderr,"Text recognition failed (%08x)\n",unsigned(error.code()));
        return 5;
    }
}
