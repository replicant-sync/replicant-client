#include <cstdio>
#include <cstdint>
#include <string>
#include <stdexcept>
extern "C" int64_t spike_roundtrip(const char* path);
extern "C" uint32_t spike_engine_hash();
int main(int argc, char** argv) {
    try { if (argc > 99) throw std::runtime_error("x"); } catch (const std::exception&) {}
    std::printf("engine hash len %u\n", spike_engine_hash());
    const std::string path = argc > 1 ? argv[1] : "/data/cpp.sqlite3";
    std::printf("roundtrip count %lld\n", (long long)spike_roundtrip(path.c_str()));
    return 0;
}
