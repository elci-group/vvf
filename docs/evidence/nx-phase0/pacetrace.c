// pacetrace: as target/rt30/tools/pacer, but prints every frame's arrival
// time (seconds from start) to OUT, one per line, for locating slow stretches.
// Usage: decoder ... -o - | pacetrace OUT
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
static int full(unsigned char *p, size_t n) { size_t got = 0; while (got < n) { ssize_t r = read(0, p + got, n - got); if (r <= 0) return 0; got += r; } return 1; }
int main(int argc, char **argv) {
  if (argc < 2) { fprintf(stderr, "usage: pacetrace OUT\n"); return 2; }
  FILE *out = fopen(argv[1], "w"); if (!out) { perror("open"); return 1; }
  double t0 = now(); unsigned char h[24];
  if (!full(h, 24) || memcmp(h, "RGBV", 4)) { fprintf(stderr, "pacetrace: no RGBV header\n"); return 1; }
  uint32_t w, hh, n; memcpy(&w, h + 4, 4); memcpy(&hh, h + 8, 4); memcpy(&n, h + 20, 4);
  size_t fb = (size_t)w * hh * 3, chunk = 1 << 24; unsigned char *buf = malloc(chunk);
  uint32_t got = 0;
  while (got < n) {
    size_t left = fb; int ok = 1;
    while (left) { size_t c = left < chunk ? left : chunk; if (!full(buf, c)) { ok = 0; break; } left -= c; }
    if (!ok) break;
    fprintf(out, "%u %.4f\n", got++, now() - t0);
  }
  fclose(out);
  return got == n ? 0 : 1;
}
