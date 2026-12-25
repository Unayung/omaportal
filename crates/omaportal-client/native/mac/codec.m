// VideoToolbox decodes what the other computer sends, and turns it into the
// pixels that every renderer knows. They stay where the GPU can read them.
#import "Viewer.h"
#import <Foundation/Foundation.h>
#import <QuartzCore/CAMetalLayer.h>
#include <SDL3/SDL.h>
#import <VideoToolbox/VideoToolbox.h>

enum { LENGTH = 4, MAX_SETS = 16 };

typedef struct {
    CMVideoFormatDescriptionRef format;
    VTDecompressionSessionRef session;
} Decoder;

static CMVideoFormatDescriptionRef describe(bool hevc, const uint8_t *sets, size_t length) {
    const uint8_t *starts[MAX_SETS];
    size_t sizes[MAX_SETS], count = 0;
    for (size_t at = 0; at + LENGTH < length && count < MAX_SETS; count++) {
        sizes[count] = OSReadBigInt32(sets, at);
        starts[count] = sets + at + LENGTH;
        at += LENGTH + sizes[count];
        if (at > length)
            return NULL;
    }
    CMVideoFormatDescriptionRef format = NULL;
    if (hevc)
        CMVideoFormatDescriptionCreateFromHEVCParameterSets(NULL, count, starts, sizes, LENGTH, NULL,
                                                            &format);
    else
        CMVideoFormatDescriptionCreateFromH264ParameterSets(NULL, count, starts, sizes, LENGTH, &format);
    return format;
}

static SDL_Colorspace colors(CMVideoFormatDescriptionRef format) {
    CFTypeRef matrix =
        CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_YCbCrMatrix);
    CFTypeRef range =
        CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_FullRangeVideo);
    bool full = range && CFBooleanGetValue(range);
    if (matrix && CFEqual(matrix, kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2))
        return full ? SDL_COLORSPACE_BT709_FULL : SDL_COLORSPACE_BT709_LIMITED;
    return full ? SDL_COLORSPACE_BT601_FULL : SDL_COLORSPACE_BT601_LIMITED;
}

void *omaportal_decoder(bool hevc, bool hardware, const uint8_t *sets, size_t length, uint32_t *color) {
    @autoreleasepool {
        Decoder *decoder = calloc(1, sizeof *decoder);
        if (!decoder)
            return NULL;
        decoder->format = describe(hevc, sets, length);
        if (decoder->format) {
            NSDictionary *how = @{
                (id)kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder : @(hardware),
            };
            NSDictionary *wanted = @{
                (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_32BGRA),
                (id)kCVPixelBufferIOSurfacePropertiesKey : @{},
                (id)kCVPixelBufferMetalCompatibilityKey : @YES,
            };
            VTDecompressionSessionCreate(NULL, decoder->format, (__bridge CFDictionaryRef)how,
                                         (__bridge CFDictionaryRef)wanted, NULL, &decoder->session);
        }
        if (!decoder->session) {
            omaportal_decoder_free(decoder);
            return NULL;
        }
        VTSessionSetProperty(decoder->session, kVTDecompressionPropertyKey_RealTime, kCFBooleanTrue);
        *color = colors(decoder->format);
        return decoder;
    }
}

void omaportal_decoder_free(void *pointer) {
    Decoder *decoder = pointer;
    if (decoder->session) {
        VTDecompressionSessionInvalidate(decoder->session);
        CFRelease(decoder->session);
    }
    if (decoder->format)
        CFRelease(decoder->format);
    free(decoder);
}

void *omaportal_decode(void *pointer, const uint8_t *units, size_t length, int32_t *why) {
    @autoreleasepool {
        Decoder *decoder = pointer;
        CMBlockBufferRef block = NULL;
        CMSampleBufferRef sample = NULL;
        __block CVPixelBufferRef picture = NULL;
        __block OSStatus status = CMBlockBufferCreateWithMemoryBlock(
            NULL, NULL, length, NULL, NULL, 0, length, kCMBlockBufferAssureMemoryNowFlag, &block);
        if (!status)
            status = CMBlockBufferReplaceDataBytes(units, block, 0, length);
        if (!status)
            status =
                CMSampleBufferCreateReady(NULL, block, decoder->format, 1, 0, NULL, 1, &length, &sample);
        if (!status) {
            // It returns after the handler, unless it is told not to wait.
            OSStatus taken = VTDecompressionSessionDecodeFrameWithOutputHandler(
                decoder->session, sample, 0, NULL,
                ^(OSStatus result, VTDecodeInfoFlags flags __unused, CVImageBufferRef image,
                  CMTime start __unused, CMTime duration __unused) {
                    status = result;
                    if (image && !picture)
                        picture = CVPixelBufferRetain(image);
                });
            if (taken)
                status = taken;
        }
        if (sample)
            CFRelease(sample);
        if (block)
            CFRelease(block);
        if (status && picture) {
            CVPixelBufferRelease(picture);
            picture = NULL;
        }
        *why = status;
        return picture;
    }
}

void omaportal_picture_keep(void *picture) { CVPixelBufferRetain(picture); }

void omaportal_picture_free(void *picture) { CVPixelBufferRelease(picture); }

void omaportal_picture_size(void *picture, int32_t *width, int32_t *height) {
    *width = (int32_t)CVPixelBufferGetWidth(picture);
    *height = (int32_t)CVPixelBufferGetHeight(picture);
}

// For renderers that can't use the picture itself.
bool omaportal_picture_copy(void *picture, void *texture) {
    if (CVPixelBufferLockBaseAddress(picture, kCVPixelBufferLock_ReadOnly))
        return SDL_SetError("The picture is out of reach");
    bool copied = SDL_UpdateTexture(texture, NULL, CVPixelBufferGetBaseAddress(picture),
                                    (int)CVPixelBufferGetBytesPerRow(picture));
    CVPixelBufferUnlockBaseAddress(picture, kCVPixelBufferLock_ReadOnly);
    return copied;
}

void omaportal_layer(void *pointer) {
    CAMetalLayer *layer = (__bridge CAMetalLayer *)pointer;
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    layer.colorspace = space;
    CGColorSpaceRelease(space);
}
