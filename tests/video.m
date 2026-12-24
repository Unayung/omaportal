// Runs the real encoder. A window can have any size, and whatever comes out
// must start with everything that the viewer needs.
#import "../crates/frostlight-mac/mac/Video.m"
#include <assert.h>

static NSData *packet;
static dispatch_semaphore_t arrived;
static bool broken;

void frostlightMedia(const uint8_t *bytes, size_t length, uint64_t timeUs, uint64_t geometry,
                     bool audio) {
    (void)timeUs;
    assert(!audio && geometry == 7);
    packet = [NSData dataWithBytes:bytes length:length];
    dispatch_semaphore_signal(arrived);
}

void fail(NSString *message) {
    printf("%s\n", message.UTF8String);
    assert(broken && [message isEqualToString:@"The video encoder returns no picture of 128×96"]);
    exit(0);
}

void frostlightExit(int32_t code) { exit(code ?: 1); }

uint64_t frostlightGeometry(void) { return 0; }

void mainFrameAcknowledged(void) {}

bool mainMirrorReady(void) { return true; }

bool retryMainMirror(void) { return false; }

CGDirectDisplayID onlineMainDisplay(void) { return 0; }

CGRect inputBounds(CGDirectDisplayID display) { return CGDisplayBounds(display); }

void trackWindow(void) {}

void sendGreeting(int w, int h, bool allowed, CGSize points) {
    (void)w, (void)h, (void)allowed, (void)points;
}

void startReader(CGDirectDisplayID screen, bool allowed) { (void)screen, (void)allowed; }

void startPatternAudio(void) {}

bool prepareAudio(void) { return false; }

void captureAudio(CMSampleBufferRef sample) { (void)sample; }

// Red rises to the right and falls again, and blue does so downwards. Noise
// is as hard to compress as a video.
static uint8_t wave(int n) { return n % 64 < 32 ? 40 + n % 64 * 5 : 40 + (63 - n % 64) * 5; }

static CVPixelBufferRef paint(int w, int h, bool noise) {
    CVPixelBufferPoolRef pool = NULL;
    CVPixelBufferRef image = NULL;
    assert(!createPixelPool(w, h, kCVPixelFormatType_32BGRA, &pool));
    assert(!CVPixelBufferPoolCreatePixelBuffer(NULL, pool, &image));
    assert(!CVPixelBufferLockBaseAddress(image, 0));
    size_t pitch = CVPixelBufferGetBytesPerRow(image);
    for (int y = 0; y < h; y++) {
        uint8_t *row = (uint8_t *)CVPixelBufferGetBaseAddress(image) + y * pitch;
        if (noise)
            arc4random_buf(row, 4 * w);
        for (int x = 0; !noise && x < w; x++)
            memcpy(row + 4 * x, (uint8_t[]){wave(y), 60, wave(x), 255}, 4);
    }
    CVPixelBufferUnlockBaseAddress(image, 0);
    CVPixelBufferPoolRelease(pool);
    return image;
}

// Whatever comes out for one picture. It must not wait for a second one.
static NSData *encode(int picture, int w, int h, bool noise, CMTime when) {
    CVPixelBufferRef image = paint(w, h, noise);
    wantedPicture = picture;
    setupEncoder(w, h);
    updateRate();
    dispatch_semaphore_wait(slots, DISPATCH_TIME_FOREVER);
    packet = nil;
    encodeImage(image, when, 7);
    CVPixelBufferRelease(image);
    if (noise)
        VTCompressionSessionCompleteFrames(encoder, kCMTimeInvalid);
    if (dispatch_semaphore_wait(arrived, dispatch_time(DISPATCH_TIME_NOW, noise ? 0 : 5 * NSEC_PER_SEC)))
        return nil;
    acknowledgeFrame(1000, 1000, 0, 1000);
    return packet;
}

// What the parameter sets in front of the picture say.
static CMFormatDescriptionRef describe(NSData *data, bool hevc) {
    const uint8_t *p = data.bytes, *sets[3];
    size_t sizes[3], count = 0, wanted = hevc ? 3 : 2;
    size_t begin = 4;
    assert(data.length > 4 && !memcmp(p, "\0\0\0\1", 4));
    for (size_t i = 4; count < wanted; i++) {
        assert(i + 4 < data.length);
        if (memcmp(p + i, "\0\0\0\1", 4))
            continue;
        assert(hevc ? (p[begin] >> 1 & 63) == 32 + count : (p[begin] & 31) == 7 + count);
        sets[count] = p + begin;
        sizes[count++] = i - begin;
        begin = i + 4;
    }
    CMFormatDescriptionRef format = NULL;
    assert(!(
        hevc
            ? CMVideoFormatDescriptionCreateFromHEVCParameterSets(NULL, 3, sets, sizes, 4, NULL, &format)
            : CMVideoFormatDescriptionCreateFromH264ParameterSets(NULL, 2, sets, sizes, 4, &format)));
    return format;
}

static int chroma(CMFormatDescriptionRef format) {
    NSDictionary *atoms = (__bridge NSDictionary *)CMFormatDescriptionGetExtension(
        format, kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms);
    NSData *config = atoms[@"hvcC"];
    assert(config.length > 16);
    return ((const uint8_t *)config.bytes)[16] & 3;
}

static void check(int picture, int w, int h, int outW, int outH) {
    @autoreleasepool {
        NSData *data = encode(picture, w, h, false, CMClockGetTime(CMClockGetHostTimeClock()));
        if (!data) {
            printf("No picture %d of %dx%d\n", picture, w, h);
            exit(1);
        }
        CMFormatDescriptionRef format = describe(data, picture != PICTURE_H264);
        CMVideoDimensions size = CMVideoFormatDescriptionGetDimensions(format);
        if (size.width != outW || size.height != outH) {
            printf("Picture %d of %dx%d arrives as %dx%d\n", picture, w, h, size.width, size.height);
            exit(1);
        }
        CFTypeRef full =
            CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_FullRangeVideo);
        assert(!full || CFEqual(full, kCFBooleanFalse));
        if (picture == PICTURE_HEVC)
            assert(chroma(format) == 1);
        if (picture == PICTURE_HEVC_444 && chroma(format) != 3)
            printf("This Mac has no 4:4:4 encoder\n");
        CFRelease(format);
    }
}

// The viewer's request comes after the first picture of a still window.
static void checkOpening(void) {
    encodeQueue = dispatch_queue_create("encoder", DISPATCH_QUEUE_SERIAL);
    CMTime now = CMClockGetTime(CMClockGetHostTimeClock());
    CFRelease(describe(encode(PICTURE_H264, 640, 400, false, now), false));
    CVPixelBufferRef image = paint(640, 400, false);
    dispatch_sync(encodeQueue, ^{
        keepOpening(image, 7);
    });
    CVPixelBufferRelease(image);
    selectPicture(PICTURE_HEVC);
    assert(!dispatch_semaphore_wait(arrived, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)));
    CFRelease(describe(packet, true));
    acknowledgeFrame(1000, 1000, 0, 1000);
    // Only then, and only once.
    selectPicture(PICTURE_H264);
    dispatch_sync(encodeQueue, ^{
        assert(settled && !opening);
    });
    assert(dispatch_semaphore_wait(arrived, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 5)));
}

// Two seconds of a video for a fast network, and two for a slow one.
static void checkRate(void) {
    double mbps[4] = {0};
    CMTime start = CMClockGetTime(CMClockGetHostTimeClock());
    for (int i = 0; i < 240; i++)
        @autoreleasepool {
            targetMbps = i < 120 ? 20 : 4;
            CMTime when = CMTimeAdd(start, CMTimeMake(i, 60));
            mbps[i / 60] += encode(PICTURE_HEVC, 1280, 800, true, when).length * 8e-6;
        }
    if (mbps[1] < 5 || mbps[1] > 30 || mbps[3] > 8 || currentMbps != 4) {
        printf("%.1f of 20 Mbps, then %.1f of 4\n", mbps[1], mbps[3]);
        exit(1);
    }
}

static bool hardware(void) {
    NSDictionary *spec =
        @{(__bridge id)kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder : @YES};
    VTCompressionSessionRef session = NULL;
    for (int i = 0; i < 2; i++) {
        if (VTCompressionSessionCreate(
                NULL, 640, 480, i ? kCMVideoCodecType_HEVC : kCMVideoCodecType_H264,
                (__bridge CFDictionaryRef)spec, NULL, NULL, encoded, NULL, &session))
            return false;
        VTCompressionSessionInvalidate(session);
        CFRelease(session);
    }
    return true;
}

int main(void) {
    @autoreleasepool {
        if (!hardware()) {
            printf("video: skipped, no hardware encoder\n");
            return 0;
        }
        arrived = dispatch_semaphore_create(0);
        startEncoder(20);
        for (int picture = PICTURE_H264; picture <= PICTURE_HEVC_444; picture++) {
            check(picture, 90, 400, 90, 400);
            check(picture, 1280, 800, 1280, 800);
            // This used to take every frame and return none.
            check(picture, 3410, 2640, 3410, 2640);
            bool scaled = picture == PICTURE_H264;
            check(picture, 3840, 2560, scaled ? 3760 : 3840, scaled ? 2496 : 2560);
        }
        checkRate();
        checkOpening();
        // To save bits it may skip pictures, but never the first one.
        for (int i = 0; i < 100; i++)
            encoded(NULL, NULL, 0, 0, NULL);
        broken = true;
        setupEncoder(128, 96);
        for (int i = 0; i < 30; i++)
            encoded(NULL, NULL, 0, 0, NULL);
    }
    return 1;
}
