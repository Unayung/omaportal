// FFmpeg's public structs change between major versions. Keep field access
// here so Rust only needs opaque handles and the installed headers define ABI.
#include <SDL3/SDL.h>
#include <libavcodec/avcodec.h>
#include <libavutil/avutil.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <stdlib.h>
#include <string.h>

// Never dereference a public FFmpeg struct using another major's layout.
bool frostlight_codec_abi(void) {
    return (avcodec_version() >> 16) == LIBAVCODEC_VERSION_MAJOR &&
           (avutil_version() >> 16) == LIBAVUTIL_VERSION_MAJOR;
}

// Window icons are optional. SDL 3.2 lacks the PNG loader, including when a
// binary built against newer headers runs on an older distribution.
#if SDL_VERSION_ATLEAST(3, 4, 0)
#pragma weak SDL_LoadPNG_IO
#endif
void frostlight_window_icon(SDL_Window *window, const uint8_t *png, size_t len) {
#if SDL_VERSION_ATLEAST(3, 4, 0)
    if (!SDL_LoadPNG_IO || !len)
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

// Never let FFmpeg silently switch reference pools in the middle of a GOP.
// The caller owns a replayable set of compressed packets for that transition.
static enum AVPixelFormat va_format(AVCodecContext *ctx, const enum AVPixelFormat *formats) {
    (void)ctx;
    for (; *formats != AV_PIX_FMT_NONE; ++formats)
        if (*formats == AV_PIX_FMT_VAAPI)
            return *formats;
    return AV_PIX_FMT_NONE;
}

// Not every distribution ships it.
bool frostlight_has_hevc(void) { return avcodec_find_decoder_by_name("hevc") != NULL; }

AVCodecContext *frostlight_decoder(bool hevc, bool vaapi) {
    // libopenh264 can hold the first IDR until the next packet. The host
    // waits for its ACK, and the viewer needs the SPS color matrix now.
    const AVCodec *codec = avcodec_find_decoder_by_name(hevc ? "hevc" : "h264");
    if (!codec)
        return NULL;
    AVCodecContext *ctx = avcodec_alloc_context3(codec);
    if (!ctx)
        return NULL;
    ctx->thread_count = vaapi ? 1 : 4;
    ctx->thread_type = FF_THREAD_SLICE;
    ctx->flags |= AV_CODEC_FLAG_LOW_DELAY;
    ctx->max_pixels = 4096 * 4096;
    if (vaapi) {
        if (av_hwdevice_ctx_create(&ctx->hw_device_ctx, AV_HWDEVICE_TYPE_VAAPI, NULL, NULL, 0) < 0) {
            avcodec_free_context(&ctx);
            return NULL;
        }
        ctx->get_format = va_format;
        ctx->err_recognition |= AV_EF_EXPLODE;
        // The window shows some while the decoder fills others.
        ctx->extra_hw_frames = 6;
    }
    if (avcodec_open2(ctx, codec, NULL) < 0)
        avcodec_free_context(&ctx);
    return ctx;
}

uint8_t *frostlight_packet(AVPacket *packet, int size) {
    av_packet_unref(packet);
    return av_new_packet(packet, size) < 0 ? NULL : packet->data;
}

// The mapped surface can have extra columns and rows. Copy just the visible
// picture into a refcounted IYUV frame before crossing to the SDL thread.
static int download(AVFrame *frame) {
    AVFrame *mapped = av_frame_alloc();
    if (!mapped)
        return AVERROR(ENOMEM);
    mapped->format = AV_PIX_FMT_NV12;
    int result = av_hwframe_map(mapped, frame, AV_HWFRAME_MAP_READ);
    int w = frame->width, h = frame->height;
    enum AVColorSpace matrix = frame->colorspace;
    enum AVColorRange range = frame->color_range;
    if (result < 0 || mapped->format != AV_PIX_FMT_NV12 || !mapped->data[0] || !mapped->data[1] ||
        w < 2 || h < 2 || w > 4096 || h > 4096 || ((w | h) & 1) ||
        mapped->linesize[0] < w || mapped->linesize[1] < w || mapped->height < h || mapped->width < w) {
        av_frame_free(&mapped);
        return result < 0 ? result : AVERROR_INVALIDDATA;
    }
    av_frame_unref(frame);
    frame->width = w;
    frame->height = h;
    frame->format = AV_PIX_FMT_YUV420P;
    frame->colorspace = matrix;
    frame->color_range = range;
    result = av_frame_get_buffer(frame, 32);
    if (result >= 0) {
        av_image_copy_plane(frame->data[0], frame->linesize[0], mapped->data[0], mapped->linesize[0], w, h);
        for (int y = 0; y < h / 2; ++y) {
            const uint8_t *restrict uv = mapped->data[1] + y * mapped->linesize[1];
            uint8_t *restrict u = frame->data[1] + y * frame->linesize[1];
            uint8_t *restrict v = frame->data[2] + y * frame->linesize[2];
            for (int x = 0; x < w / 2; ++x) {
                u[x] = uv[2 * x];
                v[x] = uv[2 * x + 1];
            }
        }
    }
    av_frame_free(&mapped);
    return result;
}

// Lets the GPU use the picture where it is. Also waits until it is complete.
static int share(AVFrame *shared, const AVFrame *frame) {
    shared->format = AV_PIX_FMT_DRM_PRIME;
    int result = av_hwframe_map(shared, frame, AV_HWFRAME_MAP_READ | AV_HWFRAME_MAP_DIRECT);
    if (result >= 0)
        result = av_frame_copy_props(shared, frame);
    if (result < 0)
        av_frame_unref(shared);
    return result;
}

// Returns 1 for a picture in main memory, and 2 if it is in video memory and in
// shared, which can be null.
int frostlight_receive(AVCodecContext *ctx, AVFrame *frame, AVFrame *shared, int *w, int *h,
                       SDL_Colorspace *color) {
    int result = avcodec_receive_frame(ctx, frame);
    if (result == AVERROR(EAGAIN))
        return 0;
    if (result < 0)
        return result;
    bool stays = false;
    if (ctx->hw_device_ctx) {
        if (frame->format != AV_PIX_FMT_VAAPI || frame->decode_error_flags ||
            (frame->flags & AV_FRAME_FLAG_CORRUPT) || !frame->hw_frames_ctx)
            return AVERROR_INVALIDDATA;
        // Some know 4:4:4, in all kinds of formats. Software has just one.
        const AVHWFramesContext *pool = (const AVHWFramesContext *)frame->hw_frames_ctx->data;
        if (pool->sw_format != AV_PIX_FMT_NV12)
            return AVERROR_INVALIDDATA;
        stays = shared && share(shared, frame) >= 0;
        if (!stays) {
            result = download(frame);
            if (result < 0)
                return result;
        }
    }
    // Older hosts send small windows in full range.
    if (frame->format == AV_PIX_FMT_YUVJ420P) {
        frame->format = AV_PIX_FMT_YUV420P;
        frame->color_range = AVCOL_RANGE_JPEG;
    }
    if (frame->format != AV_PIX_FMT_YUV420P && frame->format != AV_PIX_FMT_YUV444P &&
        frame->format != AV_PIX_FMT_VAAPI)
        return AVERROR_INVALIDDATA;
    bool full = frame->color_range == AVCOL_RANGE_JPEG;
    if (frame->colorspace == AVCOL_SPC_BT709)
        *color = full ? SDL_COLORSPACE_BT709_FULL : SDL_COLORSPACE_BT709_LIMITED;
    else
        *color = full ? SDL_COLORSPACE_BT601_FULL : SDL_COLORSPACE_BT601_LIMITED;
    *w = frame->width;
    *h = frame->height;
    return stays ? 2 : 1;
}

// SDL shows color in half the resolution only.
static uint8_t *halve(const AVFrame *frame, int plane, int w, int h) {
    uint8_t *half = malloc((size_t)w * h);
    for (int y = 0; half && y < h; ++y) {
        const uint8_t *restrict a = frame->data[plane] + 2 * y * frame->linesize[plane];
        const uint8_t *restrict b = a + frame->linesize[plane];
        uint8_t *restrict out = half + (size_t)y * w;
        for (int x = 0; x < w; ++x)
            out[x] = (a[2 * x] + a[2 * x + 1] + b[2 * x] + b[2 * x + 1] + 2) / 4;
    }
    return half;
}

// Gets the picture out of video memory if it is there.
bool frostlight_copied(AVFrame *frame) {
    return frame->format != AV_PIX_FMT_VAAPI || download(frame) >= 0;
}

bool frostlight_upload(SDL_Texture *texture, AVFrame *frame) {
    if (!frostlight_copied(frame))
        return SDL_SetError("Cannot read the decoded picture");
    if (frame->format != AV_PIX_FMT_YUV444P)
        return SDL_UpdateYUVTexture(texture, NULL, frame->data[0], frame->linesize[0], frame->data[1],
                                    frame->linesize[1], frame->data[2], frame->linesize[2]);
    int w = frame->width / 2, h = frame->height / 2;
    uint8_t *u = halve(frame, 1, w, h), *v = halve(frame, 2, w, h);
    bool done =
        u && v && SDL_UpdateYUVTexture(texture, NULL, frame->data[0], frame->linesize[0], u, w, v, w);
    free(u);
    free(v);
    return done;
}

// Used by the opt-in hardware equivalence test. Ignore row padding.
bool frostlight_same_picture(const AVFrame *a, const AVFrame *b) {
    if (a->width != b->width || a->height != b->height || a->format != b->format ||
        a->format != AV_PIX_FMT_YUV420P)
        return false;
    for (int i = 0; i < 3; ++i) {
        int rows = i ? a->height / 2 : a->height;
        int bytes = i ? a->width / 2 : a->width;
        for (int y = 0; y < rows; ++y)
            if (memcmp(a->data[i] + y * a->linesize[i], b->data[i] + y * b->linesize[i], bytes))
                return false;
    }
    return true;
}
