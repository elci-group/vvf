#define _GNU_SOURCE // sched_getcpu, CPU_ISSET and CPU-time clocks for the host build
// Headless integration of the real menu, semantic actions, and Rust decoders.
#define HOST_TEST
#define main player_entry
#include "player.c"
#undef main
#include <assert.h>
static void button(int a, int pressed) {
  SDL_Event e = {0};
  e.type = pressed ? SDL_JOYBUTTONDOWN : SDL_JOYBUTTONUP;
  e.jbutton.which = SDL_JoystickInstanceID(pad.device);
  e.jbutton.button = goya_buttons[a];
  assert(SDL_PushEvent(&e) == 1);
}
int main(void) {
  SDL_SetMainReady();
  assert(!SDL_Init(SDL_INIT_VIDEO | SDL_INIT_JOYSTICK));
  window = SDL_CreateWindow("VVF", 0, 0, 1920, 1080, SDL_WINDOW_SHOWN);
  screen = SDL_GetWindowSurface(window);
  assert(screen && screen->format->BytesPerPixel == 4);
  assert(SDL_JoystickAttachVirtual(SDL_JOYSTICK_TYPE_GAMECONTROLLER, 2, 24,
                                   1) >= 0);
  goya_connect(&pad);
  printf("rust heap: %llu MiB\n", (unsigned long long)(vvf_memory_init() >> 20));
  assert(pad.device);
  assert(!strcmp(home(screen, GOYA_IDLE), "files"));
  home_hints();
  SDL_SaveBMP(screen, "target/home.bmp");
  button(GOYA_DOWN, 1);
  button(GOYA_DOWN, 0);
  assert(!strcmp(home(screen, action(100)), "picture"));
  assert(!strcmp(home(screen, GOYA_ACTIVATE), "picture"));
  title = "Video demo";
  assert(playback(demo_vvf, 16, NULL, 0) < 0);
  button(GOYA_CANCEL, 1);
  button(GOYA_CANCEL, 0);
  assert(playback(demo_vvf, demo_vvf_len, NULL, 0) == 1);
  button(GOYA_ACTIVATE, 1);
  button(GOYA_ACTIVATE, 0);
  button(GOYA_ACTIVATE, 1);
  button(GOYA_ACTIVATE, 0);
  assert(!controls(0, 4000) && !paused);
  button(GOYA_RIGHT, 1);
  button(GOYA_RIGHT, 0);
  assert(controls(0, 4000) == 3);
  button(GOYA_LEFT, 1);
  button(GOYA_LEFT, 0);
  assert(controls(0, 4000) == 2);
  assert(!playback(demo_vvf, demo_vvf_len, NULL, 0));
  assert(!strcmp(home(screen, GOYA_DOWN), "sound"));
  title = "Sound check";
  assert(playback(chime_vvfa, 16, NULL, 1) < 0);
  assert(!playback(chime_vvfa, chime_vvfa_len, NULL, 1));
  assert(scan() == 2);
  assert(files[0].audio && !files[1].audio);
  // Streamed from disk through the stdio callbacks, as on the console.
  for (int i = 0; i < 2; i++) {
    title = files[i].name;
    assert(!run(&files[i]));
  }
  // Optional large or 4K files: SMOKE_FILES="a.vvf b.vvf". Each is stopped
  // after SMOKE_FRAMES presented frames (default 3).
  if (getenv("SMOKE_SERIAL"))
    vvf_force_serial(1);
  printf("decode threads: %s\n", vvf_threads() ? "yes" : "no (serial)");
  const char *list = getenv("SMOKE_FILES");
  if (list) {
    char buf[4096];
    snprintf(buf, sizeof buf, "%s", list);
    for (char *path = strtok(buf, " "); path; path = strtok(NULL, " ")) {
      Entry e = {0};
      snprintf(e.path, sizeof e.path, "%s", path);
      snprintf(e.name, sizeof e.name, "%s", path);
      e.audio = strstr(path, ".vvfa") != NULL;
      title = e.name;
      presented = 0;
      stop_after = getenv("SMOKE_FRAMES") ? atoi(getenv("SMOKE_FRAMES")) : 3;
      uint64_t t0 = SDL_GetTicks();
      int rc = run(&e);
      double secs = (SDL_GetTicks() - t0) / 1000.0;
      printf("%s: rc=%d frames=%d %.1f s %.2f fps\n", path, rc, presented,
             secs, presented / secs);
      fflush(stdout);
      assert(rc == 0 || rc == 1);
      stop_after = 0;
    }
  }
  // Optional decode benchmark: SMOKE_BENCH=clip.rvf (and clip.vvf beside it).
  const char *rvf = getenv("SMOKE_BENCH");
  if (rvf) {
    FILE *f = fopen(rvf, "rb");
    assert(f);
    char path[400];
    snprintf(path, sizeof path, "%s", rvf);
    char *dot = strrchr(path, '.');
    FILE *v = NULL;
    if (dot) {
      strcpy(dot, ".vvf");
      v = fopen(path, "rb");
    }
    int rc = vvf_bench(f, v, report, sizeof report);
    printf("benchmark rc=%d\n%s\n", rc, report);
    if (v)
      fclose(v);
    fclose(f);
  }
  puts("Menu, simulated input, video and audio passed");
}
