#include <dirent.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include <strings.h>
#define SDL_MAIN_HANDLED
#include "atlas.h"
#include "chime.vvfa.h"
#include "demo.vvf.h"
#include "goya_gamepad.h"
#ifdef HOST_TEST
static int stop_after, presented;
#define MEDIA "target/test-media"
#define PENDING "target/threads.pending"
#define LEGACY "target/test-media/video.vvf"
#define stage(msg) puts(msg)
static uint64_t now_us(void) { return SDL_GetTicks() * 1000ULL; }
static void wait_us(unsigned us) { SDL_Delay(us / 1000); }
#else
#include <orbis/libkernel.h>
#define MEDIA "/data/vvf"
// Present while threaded playback runs. A crash leaves it behind, and the
// next launch then decodes on one core. Delete it to try threads again.
#define PENDING "/data/vvf-threads.pending"
#define LEGACY "/data/video.vvf"
#define now_us sceKernelGetProcessTime
#define wait_us sceKernelUsleep
static void stage(const char *message) {
  int fd = sceKernelOpen("/data/vvf-player-118.log",
                         O_WRONLY | O_CREAT | O_APPEND, 0644);
  if (fd >= 0) {
    sceKernelWrite(fd, message, strlen(message));
    sceKernelWrite(fd, "\n", 1);
    sceKernelClose(fd);
  }
}
#endif

extern const char *home(SDL_Surface *, int);
extern int play(const unsigned char *, size_t);
extern int play_audio(const unsigned char *, size_t);
extern int play_file(FILE *);
extern int play_audio_file(FILE *);
extern int vvf_threads(void);
void vvf_log(const char *message) { stage(message); }
extern int companion_start(FILE *);
extern uint64_t vvf_memory_init(void);

// CPU accounting for the log (lib.rs). which: 0 = whole process, 1 = the
// calling thread. Microseconds of CPU time, or UINT64_MAX when unavailable.
#ifdef HOST_TEST
#include <pthread.h>
#include <sched.h>
#include <time.h>
uint64_t vvf_cpu_us(int which) {
  struct timespec ts;
  if (clock_gettime(which ? CLOCK_THREAD_CPUTIME_ID : CLOCK_PROCESS_CPUTIME_ID,
                    &ts))
    return UINT64_MAX;
  return (uint64_t)ts.tv_sec * 1000000u + (uint64_t)ts.tv_nsec / 1000u;
}
int vvf_current_cpu(void) { return sched_getcpu(); }
uint64_t vvf_affinity(void) {
  cpu_set_t set;
  uint64_t mask = 0;
  if (sched_getaffinity(0, sizeof set, &set))
    return 0;
  for (int i = 0; i < 64; i++)
    if (CPU_ISSET(i, &set))
      mask |= 1ull << i;
  return mask;
}
int vvf_cpumode(void) { return -1; }
#include <sys/resource.h>
uint64_t vvf_rusage_us(void) {
  struct rusage ru;
  if (getrusage(RUSAGE_SELF, &ru))
    return UINT64_MAX;
  return (uint64_t)(ru.ru_utime.tv_sec + ru.ru_stime.tv_sec) * 1000000u +
         (uint64_t)(ru.ru_utime.tv_usec + ru.ru_stime.tv_usec);
}
// The host keeps its own scheduling: pinning the calling thread works, the
// process-wide and console CPU-mode calls report "unsupported".
int vvf_pin(uint64_t mask) {
  cpu_set_t set;
  CPU_ZERO(&set);
  for (int i = 0; i < 64; i++)
    if (mask >> i & 1)
      CPU_SET(i, &set);
  return pthread_setaffinity_np(pthread_self(), sizeof set, &set);
}
int vvf_process_affinity(uint64_t mask) {
  (void)mask;
  return -1;
}
int vvf_cpumode_game(void) { return -1; }
int vvf_set_cpumode_game(int mode) {
  (void)mode;
  return -1;
}
#else
// The console kernel is FreeBSD: its CPU-time clock ids differ from the
// Linux values in the toolchain's time.h.
uint64_t vvf_cpu_us(int which) {
  struct timespec ts = {0, 0};
  if (((int (*)(int, struct timespec *))sceKernelClockGettime)(which ? 14 : 15,
                                                                &ts))
    return UINT64_MAX;
  return (uint64_t)ts.tv_sec * 1000000u + (uint64_t)ts.tv_nsec / 1000u;
}
int vvf_current_cpu(void) { return sceKernelGetCurrentCpu(); }
uint64_t vvf_affinity(void) {
  uint64_t mask = 0;
  scePthreadGetaffinity(scePthreadSelf(), &mask);
  return mask;
}
int vvf_cpumode(void) { return sceKernelGetCpumode(); }
// Process CPU time, all threads: the kernel's getrusage (FreeBSD layout:
// user then system time, each a 64-bit seconds and microseconds pair). The
// toolchain's header redirects getrusage to a time64 wrapper, so bind the
// kernel symbol directly.
int vvf_kernel_getrusage(int who, int64_t *usage) __asm__("getrusage");
uint64_t vvf_rusage_us(void) {
  int64_t ru[36] = {0};
  if (vvf_kernel_getrusage(0, ru))
    return UINT64_MAX;
  return (uint64_t)(ru[0] + ru[2]) * 1000000u + (uint64_t)(ru[1] + ru[3]);
}
// The 7th core (core 6) is shared with the system; a title opts in. These
// are the kernel's own calls; the toolchain headers do not declare them.
int sceKernelGetCpumodeGame(void);
int sceKernelSetCpumodeGame(int);
int cpuset_setaffinity(int level, int which, int64_t id, size_t size,
                       const void *mask);
int vvf_pin(uint64_t mask) {
  return ((int (*)(OrbisPthread, uint64_t))scePthreadSetaffinity)(
      scePthreadSelf(), mask);
}
// FreeBSD: CPU_LEVEL_WHICH (3), CPU_WHICH_PID (2), this process (-1).
int vvf_process_affinity(uint64_t mask) {
  return cpuset_setaffinity(3, 2, -1, sizeof mask, &mask);
}
int vvf_cpumode_game(void) { return sceKernelGetCpumodeGame(); }
int vvf_set_cpumode_game(int mode) { return sceKernelSetCpumodeGame(mode); }
#endif
extern uint64_t vvf_memory_used(void);

// One large region for the Rust heap (arena.rs). On the console it is
// direct memory, leaving 512 MiB of it for the system and SDL; on the host
// test a reserved anonymous mapping.
#ifdef HOST_TEST
#include <sys/mman.h>
void *vvf_map_arena(size_t *len) {
  size_t want = (size_t)2 << 30;
  void *p = mmap(NULL, want, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
  if (p == MAP_FAILED)
    return NULL;
  *len = want;
  return p;
}
#else
void *vvf_map_arena(size_t *len) {
  const size_t align = (size_t)2 << 20, keep = (size_t)512 << 20;
  off_t total = (off_t)sceKernelGetDirectMemorySize(), start = 0;
  size_t avail = 0;
  // The header's prototype lacks the two output pointers.
  if (((int (*)(off_t, off_t, size_t, off_t *, size_t *))
           sceKernelAvailableDirectMemorySize)(0, total, align, &start, &avail))
    return NULL;
  if (avail < keep + ((size_t)256 << 20))
    return NULL;
  size_t want = avail - keep;
  if (want > ((size_t)4 << 30))
    want = (size_t)4 << 30;
  want &= ~(align - 1);
  off_t phys = 0;
  if (sceKernelAllocateDirectMemory(0, total, want, align, 0 /* WB_ONION */,
                                    &phys))
    return NULL;
  void *addr = NULL;
  if (sceKernelMapDirectMemory(&addr, want, 0x03 /* CPU read/write */, 0, phys,
                               align)) {
    sceKernelReleaseDirectMemory(phys, want);
    return NULL;
  }
  *len = want;
  return addr;
}
#endif
extern void companion_join(void);
extern void vvf_force_serial(int);
extern void vvf_safe_mode(int);
extern int vvf_workers(void);
extern int vvf_bench(FILE *rvf, FILE *vvf, char *out, size_t cap);
#define MAX_FILE_BYTES (6LL << 30)
#define MAX_W 3840
#define MAX_H 2160

// Stream callbacks for the Rust decoders: files are read in place, never
// loaded whole, so their size is not bounded by memory.
intptr_t file_read(FILE *f, void *buf, size_t len) {
  size_t n = fread(buf, 1, len, f);
  return n || !ferror(f) ? (intptr_t)n : -1;
}
int64_t file_seek(FILE *f, int64_t offset, int whence) {
  if (fseeko(f, (off_t)offset, whence))
    return -1;
  return (int64_t)ftello(f);
}
static SDL_Window *window;
static SDL_Surface *screen;
static SDL_AudioDeviceID device;
static GoyaPad pad;
static const char *title;
static int paused;

static int action(int timeout) {
  SDL_Event e;
  // A poll sentinel can separate two queued button edges. Read the
  // current event batch directly for non-blocking playback controls.
  if (!timeout)
    SDL_PumpEvents();
  for (;;) {
    if (timeout) {
      if (!SDL_WaitEventTimeout(&e, timeout))
        return GOYA_IDLE;
      timeout = 0;
    } else if (SDL_PeepEvents(&e, 1, SDL_GETEVENT, SDL_FIRSTEVENT,
                              SDL_LASTEVENT) != 1)
      return GOYA_IDLE;
    if (e.type == SDL_QUIT)
      exit(0);
    int a = goya_input(&pad, &e);
    if (a != GOYA_IDLE)
      return a;
  }
}
static Uint32 color(unsigned c) {
  return SDL_MapRGB(screen->format, c >> 16, c >> 8, c);
}
static void box(int x, int y, int w, int h, unsigned c) {
  SDL_Rect r = {x, y, w, h};
  SDL_FillRect(screen, &r, color(c));
}
static void label(int x, int y, const char *s, unsigned c, int end) {
  SDL_PixelFormat *fmt = screen->format;
  if (SDL_MUSTLOCK(screen) && SDL_LockSurface(screen))
    return;
  for (; *s; s++) {
    unsigned k = (unsigned char)*s;
    k = (k < 32 || k > 126 ? '?' : k) - 32;
    if (x + 40 > end || x + 40 > screen->w || y + 44 > screen->h)
      break;
    for (int j = 0; j < 44; j++) {
      Uint32 *row =
          (Uint32 *)((Uint8 *)screen->pixels + (y + j) * screen->pitch) + x;
      for (int i = 0; i < 40; i++) {
        unsigned a = atlas[(k * 44 + j) * 40 + i];
        if (!a)
          continue;
        Uint8 r, g, b;
        SDL_GetRGB(row[i], fmt, &r, &g, &b);
        row[i] = SDL_MapRGB(fmt, (r * (255 - a) + (c >> 16) * a) / 255,
                            (g * (255 - a) + ((c >> 8) & 255) * a) / 255,
                            (b * (255 - a) + (c & 255) * a) / 255);
      }
    }
    x += widths[k];
  }
  if (SDL_MUSTLOCK(screen))
    SDL_UnlockSurface(screen);
}

static void home_hints(void) {
  char buf[192];
  snprintf(buf, sizeof buf, "%s / %s   Move       %s   Select",
           goya_prompts[GOYA_UP], goya_prompts[GOYA_DOWN],
           goya_prompts[GOYA_ACTIVATE]);
  label(124, 963, buf, 0x0b1425, 870);
  snprintf(buf, sizeof buf, "%s Pause    %s Stop    %s/%s Seek",
           goya_prompts[GOYA_ACTIVATE], goya_prompts[GOYA_CANCEL],
           goya_prompts[GOYA_LEFT], goya_prompts[GOYA_RIGHT]);
  label(980, 963, buf, 0xc1d8f3, 1840);
}
static void hints(int playing) {
  char buf[180];
  snprintf(buf, sizeof buf, "%s   %s       %s   %s       %s / %s   %s",
           goya_prompts[GOYA_ACTIVATE],
           playing ? (paused ? "Resume" : "Pause") : "Select",
           goya_prompts[GOYA_CANCEL], playing ? "Stop" : "Back",
           goya_prompts[playing ? GOYA_LEFT : GOYA_UP],
           goya_prompts[playing ? GOYA_RIGHT : GOYA_DOWN],
           playing ? "Seek 5 s" : "Move");
  box(0, 932, 1920, 148, 0x0b1425);
  label(124, 963, buf, 0xc1d8f3, 1850);
}
static void progress(uint64_t pos, uint64_t total) {
  char buf[96];
  snprintf(buf, sizeof buf, "%02llu:%02llu   /   %02llu:%02llu",
           (unsigned long long)(pos / 60000),
           (unsigned long long)(pos / 1000 % 60),
           (unsigned long long)(total / 60000),
           (unsigned long long)(total / 1000 % 60));
  box(0, 795, 1920, 140, 0x0b1425);
  label(124, 830, title, 0xffffff, 1300);
  label(1430, 830, buf, 0x9dbbda, 1840);
  box(124, 904, 1672, 8, 0x30435b);
  if (total)
    box(124, 904, (int)(1672 * pos / total), 8, 0x52e7c4);
  hints(1);
}
// Set by the playback loop: the audio track runs only while the picture does.
static volatile int companion_on, audio_wanted;
static int controls(uint64_t pos, uint64_t total) {
  do {
    int a = action(paused ? 40 : 0);
    if (a == GOYA_CANCEL)
      return 1;
    if (a == GOYA_ACTIVATE) {
      paused = !paused;
      if (device)
        SDL_PauseAudioDevice(device, paused || (companion_on && !audio_wanted));
      progress(pos, total);
      SDL_UpdateWindowSurface(window);
    }
    if (a == GOYA_LEFT || a == GOYA_RIGHT) {
      if (device)
        SDL_ClearQueuedAudio(device);
      return a == GOYA_LEFT ? 2 : 3;
    }
  } while (paused);
  return 0;
}

// Audio track of a video (X.vvfa beside X.vvf), decoded on a Rust thread.
// The device position is the master clock: the picture waits for it.
static volatile int companion_stop_flag;
static volatile unsigned companion_generation;
// One queued frame: 48 kHz stereo f32 (AUDIO_F32SYS, sceAudioOut FLOAT_STEREO),
// so audio reaches the device without 16-bit truncation.
#define FRAME_BYTES 8
static volatile uint64_t companion_base, companion_queued;
void vvf_healthy(void) { remove(PENDING); }
int companion_active(void) { return companion_on; }
int vvf_controls(uint64_t pos, uint64_t total) { return controls(pos, total); }
void vvf_audio_run(int on) {
  audio_wanted = on;
  if (companion_on && device)
    SDL_PauseAudioDevice(device, paused || !on);
}
uint64_t companion_clock_ms(void) {
  if (!companion_on)
    return 0;
  SDL_LockAudioDevice(device);
  uint64_t now = SDL_GetQueuedAudioSize(device) / FRAME_BYTES;
  uint64_t played = companion_queued > now ? companion_queued - now : 0;
  uint64_t ms = companion_base + played / 48;
  SDL_UnlockAudioDevice(device);
  return ms;
}
void companion_seek(uint64_t ms) {
  if (!companion_on)
    return;
  SDL_PauseAudioDevice(device, 1);
  audio_wanted = 0;
  SDL_LockAudioDevice(device);
  SDL_ClearQueuedAudio(device);
  companion_base = ms;
  companion_queued = 0;
  companion_generation++;
  SDL_UnlockAudioDevice(device);
}
unsigned companion_gen(void) { return companion_generation; }
uint64_t companion_base_ms(void) { return companion_base; }
int companion_stopping(void) { return companion_stop_flag; }
// Called on the audio thread. Keeps about 250 ms queued. Returns 1 when the
// block is stale (a seek happened) or playback is stopping.
int companion_queue(const float *samples, unsigned frames, unsigned gen) {
  for (;;) {
    if (companion_stop_flag || gen != companion_generation)
      return 1;
    if (SDL_GetQueuedAudioSize(device) <= 12000 * FRAME_BYTES)
      break;
    SDL_Delay(5);
  }
  SDL_LockAudioDevice(device);
  int stale = gen != companion_generation;
  if (!stale) {
    SDL_QueueAudio(device, samples, frames * FRAME_BYTES);
    companion_queued += frames;
  }
  SDL_UnlockAudioDevice(device);
  return stale;
}

// Scale any picture up to 3840x2160 onto the 1080p surface and show it.
// Source columns come from a table built once per size, so no pixel costs a
// division; repeated scan lines are copied. Returns 0, 1 to stop (host
// test), or -1.
static unsigned *xmap, xmap_w, xmap_dw;
int vvf_show(const unsigned char *src, unsigned w, unsigned h, size_t pitch,
             uint64_t pos, uint64_t total, int clear) {
  if (!w || !h || w > MAX_W || h > MAX_H)
    return -1;
#ifdef HOST_TEST
  if (stop_after && ++presented > stop_after)
    return 1;
#endif
  unsigned dw = screen->w, dh = screen->h;
  if (w * dh > h * dw)
    dh = h * dw / w;
  else
    dw = w * dh / h;
  if (!dw || !dh)
    return -1;
  if (xmap_w != w || xmap_dw != dw) {
    unsigned *m = realloc(xmap, dw * sizeof *m);
    if (!m)
      return -1;
    xmap = m;
    for (unsigned x = 0; x < dw; x++)
      xmap[x] = (unsigned)((uint64_t)x * w / dw) * 3;
    xmap_w = w;
    xmap_dw = dw;
  }
  if (clear)
    SDL_FillRect(screen, NULL, 0);
  if (SDL_MUSTLOCK(screen) && SDL_LockSurface(screen))
    return -1;
  const SDL_PixelFormat *f = screen->format;
  const unsigned rs = f->Rshift, gs = f->Gshift, bs = f->Bshift;
  const Uint32 am = f->Amask;
  int prev = -1;
  for (unsigned y = 0; y < dh; y++) {
    int sy = (int)((uint64_t)y * h / dh);
    Uint32 *out = (Uint32 *)((Uint8 *)screen->pixels +
                             ((screen->h - dh) / 2 + y) * screen->pitch) +
                  (screen->w - dw) / 2;
    if (sy == prev) {
      memcpy(out, (Uint8 *)out - screen->pitch, dw * 4);
      continue;
    }
    prev = sy;
    const Uint8 *row = src + sy * pitch;
    if (dw == w) {
      for (unsigned x = 0; x < dw; x++, row += 3)
        out[x] = ((Uint32)row[0] << rs) | ((Uint32)row[1] << gs) |
                 ((Uint32)row[2] << bs) | am;
    } else {
      for (unsigned x = 0; x < dw; x++) {
        const Uint8 *p = row + xmap[x];
        out[x] = ((Uint32)p[0] << rs) | ((Uint32)p[1] << gs) |
                 ((Uint32)p[2] << bs) | am;
      }
    }
  }
  if (SDL_MUSTLOCK(screen))
    SDL_UnlockSurface(screen);
  if (paused)
    progress(pos, total);
  return SDL_UpdateWindowSurface(window) ? -1 : 0;
}

// Shown while the frame buffer fills: over the last picture, or the
// opening screen before the first one.
void vvf_buffering(unsigned percent, uint64_t pos, uint64_t total) {
  char buf[96];
  snprintf(buf, sizeof buf, "BUFFERING   %u%%", percent);
  box(0, 795, 1920, 140, 0x0b1425);
  label(124, 830, buf, 0x52e7c4, 900);
  snprintf(buf, sizeof buf, "%02llu:%02llu   /   %02llu:%02llu",
           (unsigned long long)(pos / 60000),
           (unsigned long long)(pos / 1000 % 60),
           (unsigned long long)(total / 60000),
           (unsigned long long)(total / 1000 % 60));
  label(1430, 830, buf, 0x9dbbda, 1840);
  box(124, 904, 1672, 8, 0x30435b);
  box(124, 904, (int)(1672 * percent / 100), 8, 0xffaf98);
  hints(1);
  SDL_UpdateWindowSurface(window);
}

static uint64_t next_meter;
int queue_pcm(const float *samples, unsigned frames, uint64_t pos,
              uint64_t total) {
  if (!device)
    return -1;
  // Bound consecutive stalls without charging time spent paused.
  int stalls = 0;
  while (SDL_GetQueuedAudioSize(device) > 12000 * FRAME_BYTES) {
    int a = controls(pos, total);
    if (a)
      return a;
    if (++stalls > 1000)
      return -1;
    SDL_Delay(5);
  }
  if (SDL_QueueAudio(device, samples, frames * FRAME_BYTES))
    return -1;
  if (!paused && SDL_GetAudioDeviceStatus(device) == SDL_AUDIO_PAUSED)
    SDL_PauseAudioDevice(device, 0);
  if (now_us() >= next_meter) {
    SDL_FillRect(screen, NULL, color(0x0b1425));
    label(124, 115, "VVFA    /    NOW PLAYING", 0x52e7c4, 1800);
    for (unsigned i = 0; i < 64; i++) {
      float peak = 0;
      for (unsigned x = i * frames / 64; x < (i + 1) * frames / 64; x++)
        for (int c = 0; c < 2; c++) {
          float v = fabsf(samples[2 * x + c]);
          if (v > peak)
            peak = v;
        }
      int h = 4 + (int)(peak * 230);
      box(128 + i * 26, 465 - h, 16, h * 2, 0x52e7c4);
    }
    progress(pos, total);
    SDL_UpdateWindowSurface(window);
    next_meter = now_us() + 100000;
  }
  return controls(pos, total);
}

// Play an embedded buffer, or `file` when data is NULL.
static int playback(const unsigned char *data, size_t n, FILE *file,
                    int audio) {
  paused = 0;
  next_meter = 0;
  if (!audio) {
    FILE *mark = vvf_threads() ? fopen(PENDING, "w") : NULL;
    if (mark)
      fclose(mark);
    int rc = data ? play(data, n) : play_file(file);
    if (mark)
      remove(PENDING);
    return rc;
  }
  if (!SDL_WasInit(SDL_INIT_AUDIO) && SDL_InitSubSystem(SDL_INIT_AUDIO))
    return -4;
  SDL_AudioSpec spec = {0};
  spec.freq = 48000;
  spec.format = AUDIO_F32SYS;
  spec.channels = 2;
  spec.samples = 1024;
  device = SDL_OpenAudioDevice(NULL, 0, &spec, NULL, 0);
  if (!device)
    return -4;
  int rc = data ? play_audio(data, n) : play_audio_file(file);
  uint64_t start = now_us();
  while (!rc && SDL_GetQueuedAudioSize(device) && now_us() - start < 2000000) {
    if (action(10) == GOYA_CANCEL)
      break;
  }
  SDL_CloseAudioDevice(device);
  device = 0;
  return rc;
}

typedef struct {
  char path[320];
  char name[256];
  int audio;
} Entry;
static Entry files[256];
static int compare(const void *a, const void *b) {
  return strcmp(((const Entry *)a)->name, ((const Entry *)b)->name);
}
static int scan(void) {
  int n = 0;
  FILE *legacy = fopen(LEGACY, "rb");
  if (legacy) {
    fclose(legacy);
    files[n++] = (Entry){LEGACY, "/data/video.vvf", 0};
  }
  DIR *d = opendir(MEDIA);
  if (d) {
    struct dirent *e;
    while (n < 256 && (e = readdir(d))) {
      const char *s = e->d_name, *ext = strrchr(s, '.');
      if (*s == '.' || !ext || strchr(s, '/'))
        continue;
      // 0 video, 1 audio, 2 decode benchmark (RVF prototype).
      int audio = !strcasecmp(ext, ".vvfa") ? 1 : !strcasecmp(ext, ".rvf") ? 2 : 0;
      if (!audio && strcasecmp(ext, ".vvf"))
        continue;
      snprintf(files[n].path, sizeof files[n].path, "%s/%s", MEDIA, s);
      snprintf(files[n].name, sizeof files[n].name, "%s", s);
      files[n++].audio = audio;
    }
    closedir(d);
  }
  qsort(files, n, sizeof *files, compare);
  return n;
}
// What memory this process can actually get, for the startup log.
static void memory_report(void) {
#ifndef HOST_TEST
  char buf[200];
  size_t flexible = 0;
  ((int (*)(size_t *))sceKernelAvailableFlexibleMemorySize)(&flexible);
  size_t direct = sceKernelGetDirectMemorySize();
  void *blocks[72];
  int n = 0;
  while (n < 72 && (blocks[n] = malloc((size_t)64 << 20)))
    n++;
  for (int i = 0; i < n; i++)
    free(blocks[i]);
  snprintf(buf, sizeof buf,
           "memory: flexible free %zu MiB, direct %zu MiB, malloc %d MiB "
           "(probe stops at 4608)",
           flexible >> 20, direct >> 20, n * 64);
  stage(buf);
#endif
}

static void opening(void) {
  SDL_FillRect(screen, NULL, color(0x0b1425));
  label(124, 115, "OPENING", 0x52e7c4, 1800);
  label(124, 400, title, 0xffffff, 1800);
  label(124, 490, "Large and 4K files can take a while to start.", 0xa9c2de,
        1800);
  SDL_UpdateWindowSurface(window);
}
// Open X.vvfa beside X.vvf and start its thread with the device paused;
// the first video frame starts it. NULL when there is none or it fails.
static FILE *companion_open(const char *video) {
  char path[340];
  snprintf(path, sizeof path, "%sa", video);
  FILE *f = fopen(path, "rb");
  if (!f)
    return NULL;
  SDL_AudioSpec spec = {0};
  spec.freq = 48000;
  spec.format = AUDIO_F32SYS;
  spec.channels = 2;
  spec.samples = 1024;
  if ((!SDL_WasInit(SDL_INIT_AUDIO) && SDL_InitSubSystem(SDL_INIT_AUDIO)) ||
      !(device = SDL_OpenAudioDevice(NULL, 0, &spec, NULL, 0))) {
    stage("audio track: no audio device");
    fclose(f);
    return NULL;
  }
  companion_stop_flag = audio_wanted = 0;
  companion_base = companion_queued = 0;
  companion_generation++;
  companion_on = 1;
  if (companion_start(f)) {
    stage("audio track: no thread, video only");
    companion_on = 0;
    SDL_CloseAudioDevice(device);
    device = 0;
    fclose(f);
    return NULL;
  }
  stage("audio track: playing with video");
  return f;
}
static void companion_close(FILE *f) {
  if (!f)
    return;
  companion_stop_flag = 1;
  companion_join();
  companion_on = 0;
  SDL_CloseAudioDevice(device);
  device = 0;
  fclose(f);
}
static int run(const Entry *entry) {
  FILE *f = fopen(entry->path, "rb");
  if (!f)
    return -1;
  int rc = -1;
  if (!fseeko(f, 0, SEEK_END)) {
    off_t n = ftello(f);
    if (n > MAX_FILE_BYTES)
      rc = -5;
    else if (n > 0 && !fseeko(f, 0, SEEK_SET)) {
      opening();
      FILE *track = entry->audio ? NULL : companion_open(entry->path);
      rc = playback(NULL, 0, f, entry->audio);
      companion_close(track);
    }
  }
  fclose(f);
  return rc;
}
static void notice(int rc) {
  if (rc >= 0)
    return;
  stage("playback failed");
  SDL_FillRect(screen, NULL, color(0x0b1425));
  label(124, 400, "Playback unavailable", 0xffaf98, 1800);
  label(124, 490,
        rc == -5   ? "File exceeds 6 GiB."
        : rc == -6 ? "Video exceeds 3840x2160 or the 4.5 GiB decoder budget."
        : rc == -4
            ? "Audio device unavailable."
            : "Check the file format, channel count and video dimensions.",
        0xffffff, 1800);
  label(124, 605, "Press a button to return", 0xa9c2de, 1800);
  SDL_UpdateWindowSurface(window);
  while (action(100) == GOYA_IDLE) {
  }
}
// Decode benchmark of an RVF file (PS4 60 fps study), against the VVF file
// of the same name when there is one. Results stay on screen and in the log.
static char report[4096];
void vvf_bench_progress(int permille, const char *step, const char *lines) {
  SDL_PumpEvents();
  SDL_FillRect(screen, NULL, color(0x0b1425));
  label(124, 60, "DECODE BENCHMARK", 0x52e7c4, 1800);
  char buf[4096];
  snprintf(buf, sizeof buf, "%s", lines);
  int y = 150;
  for (char *line = strtok(buf, "\n"); line && y < 860;
       line = strtok(NULL, "\n"), y += 52)
    label(124, y, line, 0xe0edff, 1880);
  if (permille < 1000) {
    char text[300];
    snprintf(text, sizeof text, "%s  (%d%%)", step, permille / 10);
    label(124, 905, text, 0xa9c2de, 1800);
    SDL_Rect track = {124, 960, 1672, 24};
    SDL_FillRect(screen, &track, color(0x1d2d48));
    int clamped = permille < 0 ? 0 : permille > 1000 ? 1000 : permille;
    SDL_Rect bar = {124, 960, 1672 * clamped / 1000, 24};
    SDL_FillRect(screen, &bar, color(0x52e7c4));
  }
  SDL_UpdateWindowSurface(window);
}
static int bench(const Entry *entry) {
  SDL_FillRect(screen, NULL, color(0x0b1425));
  label(124, 115, "DECODE BENCHMARK", 0x52e7c4, 1800);
  label(124, 400, title, 0xffffff, 1800);
  label(124, 490, "Decoding without display. This takes a few minutes.", 0xa9c2de,
        1800);
  SDL_UpdateWindowSurface(window);
  FILE *f = fopen(entry->path, "rb");
  if (!f)
    return -1;
  char path[340];
  snprintf(path, sizeof path, "%s", entry->path);
  char *dot = strrchr(path, '.');
  FILE *v = NULL;
  if (dot) {
    strcpy(dot, ".vvf");
    v = fopen(path, "rb");
  }
  stage("benchmark");
  int rc = vvf_bench(f, v, report, sizeof report);
  if (v)
    fclose(v);
  fclose(f);
  SDL_FillRect(screen, NULL, color(0x0b1425));
  label(124, 60, "DECODE BENCHMARK", 0x52e7c4, 1800);
  int y = 150;
  for (char *line = strtok(report, "\n"); line && y < 960;
       line = strtok(NULL, "\n"), y += 52)
    label(124, y, line, 0xe0edff, 1880);
  label(124, 1000, rc ? "Stopped early: see the log." : "Press a button to return",
        0xa9c2de, 1800);
  SDL_UpdateWindowSurface(window);
  while (action(100) == GOYA_IDLE) {
  }
  return rc;
}
static void browse(void) {
  int n = scan(), selected = 0;
  for (;;) {
    SDL_FillRect(screen, NULL, color(0x0b1425));
    label(124, 74, "LIBRARY    /    /data/vvf/", 0x52e7c4, 1840);
    if (!n)
      label(124, 370,
            "Add .vvf or .vvfa files to /data/vvf/ and reopen this folder.",
            0xe0edff, 1810);
    for (int i = selected / 8 * 8; i < n && i < selected / 8 * 8 + 8; i++) {
      int y = 180 + 90 * (i % 8);
      box(124, y, 1672, 80, i == selected ? 0x52e7c4 : 0x182941);
      label(155, y + 17, files[i].name, i == selected ? 0x0b1425 : 0xe0edff,
            1550);
      label(1620, y + 17,
            files[i].audio == 2 ? "BENCH" : files[i].audio ? "VVFA" : "VVF",
            i == selected ? 0x0b1425 : 0x96b8d9, 1790);
    }
    hints(0);
    SDL_UpdateWindowSurface(window);
    int a;
    do {
      a = action(100);
    } while (a == GOYA_IDLE);
    if (a == GOYA_CANCEL || (!n && a == GOYA_ACTIVATE))
      return;
    if (a == GOYA_DOWN && selected + 1 < n)
      selected++;
    if (a == GOYA_UP && selected)
      selected--;
    if (a == GOYA_ACTIVATE && n) {
      title = files[selected].name;
      if (files[selected].audio == 2)
        bench(&files[selected]);
      else
        notice(run(&files[selected]));
    }
  }
}

int main(void) {
  stage("main");
  SDL_SetMainReady();
  if (SDL_Init(SDL_INIT_VIDEO | SDL_INIT_JOYSTICK) != 0)
    return 1;
  window = SDL_CreateWindow("VVF", 0, 0, 1920, 1080, SDL_WINDOW_SHOWN);
  if (!window)
    return 2;
  screen = SDL_GetWindowSurface(window);
  if (!screen || screen->format->BytesPerPixel != 4)
    return 3;
  goya_connect(&pad);
  FILE *pending = fopen(PENDING, "r");
  if (pending) {
    fclose(pending);
    vvf_safe_mode(1);
    stage("threaded playback did not finish last time: 3 workers, 1 window ahead");
  }
  memory_report();
  {
    char buf[96];
    snprintf(buf, sizeof buf, "rust heap: %llu MiB of direct memory",
             (unsigned long long)(vvf_memory_init() >> 20));
    stage(buf);
  }
  int threads = vvf_threads();
  char workers[40];
  snprintf(workers, sizeof workers, "decode threads: %d workers", vvf_workers());
  stage(threads ? workers
                      : "decode threads: unavailable, serial windows");
  stage("menu ready");
  int a = GOYA_IDLE;
  for (;;) {
    const char *item = home(screen, a);
    if (!item)
      return 4;
    if (a == GOYA_ACTIVATE) {
      stage(item);
      if (!strcmp(item, "files"))
        browse();
      else {
        int audio = !strcmp(item, "sound");
        title = audio ? "Sound check" : "Video demo";
        notice(audio ? playback(chime_vvfa, chime_vvfa_len, NULL, 1)
                     : playback(demo_vvf, demo_vvf_len, NULL, 0));
      }
      a = GOYA_IDLE;
      continue;
    }
    home_hints();
    if (SDL_UpdateWindowSurface(window))
      return 5;
    do {
      a = action(100);
    } while (a == GOYA_IDLE);
  }
}
#include <errno.h>
#include <pthread.h>
#ifndef HOST_TEST
int pthread_setname_np(pthread_t thread, const char *name) {
  (void)thread;
  (void)name;
  return ENOTSUP;
}
#endif
