// SDL's own choice for macOS, without everything the viewer never asks for. An
// app that can't use a camera doesn't have to explain why it could.
#include <SDL_build_config_macos.h>

#undef SDL_CAMERA_DRIVER_COREMEDIA
#undef SDL_JOYSTICK_HIDAPI
#undef SDL_JOYSTICK_IOKIT
#undef SDL_JOYSTICK_MFI
#undef SDL_JOYSTICK_VIRTUAL
#undef SDL_HAPTIC_IOKIT
#undef SDL_AUDIO_DRIVER_DISK
#undef SDL_VIDEO_DRIVER_OFFSCREEN
#undef SDL_VIDEO_OPENGL
#undef SDL_VIDEO_OPENGL_CGL
#undef SDL_VIDEO_OPENGL_EGL
#undef SDL_VIDEO_OPENGL_ES2
#undef SDL_VIDEO_OPENGL_GLX
#undef SDL_VIDEO_RENDER_OGL
#undef SDL_VIDEO_RENDER_OGL_ES2
#undef SDL_VIDEO_VULKAN
#undef SDL_VIDEO_RENDER_GPU
#undef SDL_GPU_METAL
#undef SDL_GPU_VULKAN

#define SDL_CAMERA_DISABLED 1
#define SDL_JOYSTICK_DISABLED 1
#define SDL_JOYSTICK_DUMMY 1
#define SDL_HAPTIC_DISABLED 1
#define SDL_HAPTIC_DUMMY 1
#define SDL_HIDAPI_DISABLED 1
#define SDL_SENSOR_DISABLED 1
#define SDL_GPU_DISABLED 1
#define SDL_DIALOG_DISABLED 1
#define SDL_DIALOG_DUMMY 1
#define SDL_TRAY_DUMMY 1
