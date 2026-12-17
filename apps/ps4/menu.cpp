// Bridge a validated Pollo scene to the media engine by stable action name.
#include "goya_gamepad.h"
#include "pollo.hpp"
#include "scene.pscn.h"

extern "C" const char *home(SDL_Surface *screen, int action) {
  static pollo::Runtime menu;
  static std::vector<uint8_t> pixels;
  if (!menu.loaded()) {
    std::string error;
    if (!menu.load({scene_pscn, scene_pscn + scene_pscn_len}, nullptr, error))
      return nullptr;
    pixels.resize(size_t(menu.bundle().width) * menu.bundle().height * 4);
  }
  if (action >= 0 && action < GOYA_IDLE) {
    pollo::Event event;
    event.device = goya_device;
    constexpr pollo::Input actions[] = {
        pollo::Input::Up,    pollo::Input::Down,     pollo::Input::Left,
        pollo::Input::Right, pollo::Input::Activate, pollo::Input::Cancel};
    event.input = actions[action];
    menu.handle(event);
    menu.drain_trace();
  }
  const auto &b = menu.bundle();
  if (menu.focus() >= b.buttons.size())
    return nullptr;
  if (action != GOYA_ACTIVATE) {
    pollo::compose(b, menu.focus(), pixels.data());
    auto *frame =
        SDL_CreateRGBSurfaceWithFormatFrom(pixels.data(), b.width, b.height, 32,
                                           b.width * 4, SDL_PIXELFORMAT_RGBA32);
    if (!frame)
      return nullptr;
    SDL_SetSurfaceBlendMode(frame, SDL_BLENDMODE_NONE);
    int rc = SDL_BlitSurface(frame, nullptr, screen, nullptr);
    SDL_FreeSurface(frame);
    if (rc < 0)
      return nullptr;
  }
  return b.buttons[menu.focus()].name.c_str();
}
