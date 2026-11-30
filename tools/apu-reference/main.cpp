// Plays a 2A03 register log through a reference APU: blargg's Nes_Apu (Nes_Snd_Emu
// 0.1.8), as shipped in Game_Music_Emu. Written for Caticom's differential test; see
// README.md. Only this file is ours: the reference's source is downloaded into
// target/ at a pinned version and never enters the repository.
//
//   apu-reference <log> <seconds> <out.f32>
//
// The log has one write per line: "<CPU cycle> <address> <value>", in decimal. The
// output is mono at 48 kHz, as little-endian f32 (Blip_Buffer's 16-bit samples / 32768).
// Equalisation is flat: no treble roll-off and no bass high-pass, so what comes out
// is the chip, band-limited.

#include "Blip_Buffer.h"
#include "Nes_Apu.h"

#include <cstdio>
#include <cstdlib>
#include <vector>

namespace {
const long CPU_HZ = 1789773;
const long SAMPLE_RATE = 48000;
const long FRAME = 8000; // CPU cycles per emulation frame; any length works

struct Write {
  long long cycle;
  unsigned address;
  int value;
};
}  // namespace

int main(int argc, char** argv) {
  if (argc != 4) {
    std::fprintf(stderr, "usage: apu-reference <log> <seconds> <out.f32>\n");
    return 2;
  }
  std::FILE* in = std::fopen(argv[1], "r");
  if (!in) {
    std::fprintf(stderr, "cannot read %s\n", argv[1]);
    return 1;
  }
  std::vector<Write> log;
  Write w;
  while (std::fscanf(in, "%lld %u %d", &w.cycle, &w.address, &w.value) == 3) log.push_back(w);
  std::fclose(in);
  const double seconds = std::atof(argv[2]);

  Blip_Buffer buffer;
  if (buffer.set_sample_rate(SAMPLE_RATE, 1000)) {
    std::fprintf(stderr, "out of memory\n");
    return 1;
  }
  buffer.clock_rate(CPU_HZ);
  buffer.bass_freq(0);

  Nes_Apu apu;
  apu.output(&buffer);
  apu.treble_eq(blip_eq_t(0));
  apu.volume(1.0);

  const long long total = static_cast<long long>(seconds * CPU_HZ);
  std::vector<blip_sample_t> block(SAMPLE_RATE);
  std::vector<float> out;
  size_t next = 0;
  for (long long start = 0; start < total; start += FRAME) {
    while (next < log.size() && log[next].cycle < start + FRAME) {
      apu.write_register(static_cast<nes_time_t>(log[next].cycle - start), log[next].address, log[next].value);
      next++;
    }
    apu.end_frame(FRAME);
    buffer.end_frame(FRAME);
    long n = buffer.read_samples(block.data(), static_cast<long>(block.size()));
    for (long i = 0; i < n; i++) out.push_back(block[i] / 32768.0f);
  }

  std::FILE* file = std::fopen(argv[3], "wb");
  if (!file) {
    std::fprintf(stderr, "cannot write %s\n", argv[3]);
    return 1;
  }
  std::fwrite(out.data(), sizeof(float), out.size(), file);
  std::fclose(file);
  return 0;
}
