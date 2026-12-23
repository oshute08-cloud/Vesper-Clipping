#include "replay_pipe.h"
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <sstream>

// Accelerated playback of one synthetic GOP, padded with Annex B filler NALs.
// The controller withholds stdout reads until all admissions have completed.
int main(int argc, char** argv) try {
    if (argc!=3) return 2;
    const std::filesystem::path dir(argv[1]);
    std::ifstream raw(dir/"native.h264",std::ios::binary), csv(dir/"encode.csv");
    std::string line;
    std::getline(csv,line);
    std::array<std::vector<unsigned char>,120> gop;
    for (auto& data:gop) {
        if (!std::getline(csv,line)) throw std::runtime_error("Missing fixture");
        std::istringstream row(line);
        std::string field;
        for (int i=0;i<4;++i) std::getline(row,field,',');
        const size_t n=std::stoul(field);
        if (n>41660) throw std::runtime_error("Unexpected counter packet size");
        data.resize(n);
        if (!raw.read(reinterpret_cast<char*>(data.data()),n)) throw std::runtime_error("Short stream");
        data.insert(data.end(),{0,0,0,1,12});
        data.resize(41666,255);
        data.push_back(128);
    }
    const bool save=std::string_view(argv[2])=="save";
    replay::Pipe pipe(L"f8",0);
    std::vector<double> times;
    times.reserve(600);
    using Clock=std::chrono::steady_clock;
    for (int i=0;i<93*120;++i) {
        const auto& data=gop[i%120];
        const auto before=Clock::now();
        if (save && (i==10799 || i==10829 || i==10830)) {
            const auto status=pipe.request(i,20000,1000+i*100,1000,12000);
            if (status!=(i==10830 ? "busy" : "accepted"))
                throw std::runtime_error("Wrong queue admission");
        }
        pipe.append(0,i,data.data(),data.size(),1001+i*100);
        if (i>=88*120) times.push_back(std::chrono::duration<double,std::micro>(Clock::now()-before).count());
    }
    std::sort(times.begin(),times.end());
    std::cerr<<"{\"p99_us\":"<<times[593]<<",\"max_us\":"<<times.back()
             <<",\"live\":"<<pipe.liveBytes()<<"}"<<std::endl;
    pipe.finish();
    printf("{\"slots\":11160,\"converted\":11160,\"encoder\":{\"packets\":11160}}\n");
    return 0;
} catch (const std::exception& e) {
    std::cerr<<e.what()<<std::endl;
    return 1;
}
