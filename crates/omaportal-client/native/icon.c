#include <SDL3/SDL.h>
#include <stddef.h>
#include <stdint.h>

// Window icons are optional. SDL 3.2 lacks the PNG loader, including when a
// binary built against newer headers runs on an older distribution.
#if SDL_VERSION_ATLEAST(3, 4, 0) && !defined(__APPLE__)
#pragma weak SDL_LoadPNG_IO
#endif
void omaportal_window_icon(SDL_Window *window, const uint8_t *png, size_t len) {
#if SDL_VERSION_ATLEAST(3, 4, 0)
    if (!&SDL_LoadPNG_IO || !len)
        return;
    SDL_IOStream *io = SDL_IOFromConstMem(png, len);
    SDL_Surface *surface = io ? SDL_LoadPNG_IO(io, true) : NULL;
    if (surface) {
        SDL_SetWindowIcon(window, surface);
        SDL_DestroySurface(surface);
    }
#else
    (void)window;
    (void)png;
    (void)len;
#endif
}
