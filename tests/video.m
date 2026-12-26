// Runs the real encoder. A window can have any size, and whatever comes out
// must start with everything that the viewer needs.
#import "../crates/omaportal-host/mac/Video.m"
#include <assert.h>
#include <objc/runtime.h>

static NSMutableArray<NSData *> *packets;
static dispatch_semaphore_t arrived;
static bool broken;

void omaportalMedia(const uint8_t *bytes, size_t length, uint64_t timeUs, uint64_t geometry,
                     bool audio) {
    (void)timeUs;
    assert(!audio && geometry == 7);
    @synchronized(packets) {
        [packets addObject:[NSData dataWithBytes:bytes length:length]];
    }
    dispatch_semaphore_signal(arrived);
}

static NSData *next(double seconds) {
    if (dispatch_semaphore_wait(arrived,
                                dispatch_time(DISPATCH_TIME_NOW, (int64_t)(seconds * NSEC_PER_SEC))))
        return nil;
    acknowledgeFrame(1000, 1000, 0, 1000);
    @synchronized(packets) {
        NSData *packet = packets[0];
        [packets removeObjectAtIndex:0];
        return packet;
    }
}

void fail(NSString *message) {
    printf("%s\n", message.UTF8String);
    assert(broken && [message isEqualToString:@"The video encoder returns no picture of 128×96"]);
    exit(0);
}

void omaportalExit(int32_t code) { exit(code ?: 1); }

uint64_t omaportalGeometry(void) { return 7; }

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
// is as hard to compress as a video. Print is about as hard as text.
static uint8_t wave(int n) { return n % 64 < 32 ? 40 + n % 64 * 5 : 40 + (63 - n % 64) * 5; }

static void print(uint8_t *row, int w, int y, unsigned seed) {
    memset(row, 255, 4 * w);
    for (int x = 8; y % 18 < 11 && x + 8 < w; x += 9) {
        unsigned letter = (x * 31 + y / 18 * 131 + seed) * 2654435761u;
        unsigned dots = (letter >> 9 | 1) * 1664525u >> (y % 18 + 3);
        for (int i = 0; letter % 7 && i < 7; i++)
            if (dots >> i & 1)
                memset(row + 4 * (x + i), 30, 3);
    }
}

static CVPixelBufferRef page(int w, int h, unsigned seed, int top) {
    CVPixelBufferPoolRef pool = NULL;
    CVPixelBufferRef image = NULL;
    assert(!createPixelPool(w, h, kCVPixelFormatType_32BGRA, &pool));
    assert(!CVPixelBufferPoolCreatePixelBuffer(NULL, pool, &image));
    assert(!CVPixelBufferLockBaseAddress(image, 0));
    for (int y = 0; y < h; y++)
        print((uint8_t *)CVPixelBufferGetBaseAddress(image) + y * CVPixelBufferGetBytesPerRow(image), w,
              top + y, seed);
    CVPixelBufferUnlockBaseAddress(image, 0);
    CVPixelBufferPoolRelease(pool);
    return image;
}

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
    encodeImage(image, when, 7);
    CVPixelBufferRelease(image);
    if (noise)
        VTCompressionSessionCompleteFrames(encoder, kCMTimeInvalid);
    return next(noise ? 0 : 5);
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

// Shows the packets like a viewer. Only what follows a keyframe makes sense.
static CVPixelBufferRef shown;

static void show(void *ctx, void *ref, OSStatus status, VTDecodeInfoFlags flags, CVImageBufferRef image,
                 CMTime pts, CMTime duration) {
    (void)ctx, (void)ref, (void)flags, (void)pts, (void)duration;
    assert(!status && image);
    CVPixelBufferRelease(shown);
    shown = (CVPixelBufferRef)CVPixelBufferRetain(image);
}

static void decode(NSData *data, bool hevc) {
    static VTDecompressionSessionRef decoder;
    static CMFormatDescriptionRef format;
    NSMutableData *units = [data mutableCopy];
    uint8_t *p = units.mutableBytes;
    size_t length = units.length, picture = 0;
    bool key = hevc ? (p[4] >> 1 & 63) == 32 : (p[4] & 31) == 7;
    // Sizes instead of start codes, and no parameter sets.
    for (size_t at = 0, next; at < length; at = next) {
        for (next = at + 4; next < length && (next + 4 > length || memcmp(p + next, "\0\0\0\1", 4));
             next++)
            ;
        int type = hevc ? p[at + 4] >> 1 & 63 : p[at + 4] & 31;
        if (hevc ? type >= 32 && type <= 34 : type == 7 || type == 8)
            picture = next;
        uint32_t size = htonl(next - at - 4);
        memcpy(p + at, &size, 4);
    }
    if (key) {
        if (decoder) {
            VTDecompressionSessionInvalidate(decoder);
            CFRelease(decoder);
            CFRelease(format);
        }
        format = describe(data, hevc);
        NSDictionary *output =
            @{(__bridge id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_32BGRA)};
        VTDecompressionOutputCallbackRecord callback = {show, NULL};
        assert(!VTDecompressionSessionCreate(NULL, format, NULL, (__bridge CFDictionaryRef)output,
                                             &callback, &decoder));
    }
    CMBlockBufferRef block = NULL;
    CMSampleBufferRef sample = NULL;
    size_t size = length - picture;
    assert(!CMBlockBufferCreateWithMemoryBlock(NULL, NULL, size, NULL, NULL, 0, size,
                                               kCMBlockBufferAssureMemoryNowFlag, &block));
    assert(!CMBlockBufferReplaceDataBytes(p + picture, block, 0, size));
    assert(!CMSampleBufferCreateReady(NULL, block, format, 1, 0, NULL, 1, &size, &sample));
    assert(!VTDecompressionSessionDecodeFrame(decoder, sample, 0, NULL, NULL));
    CFRelease(sample);
    CFRelease(block);
}

// How close the brightness comes to the original, in decibels.
static double likeness(CVPixelBufferRef image) {
    double sum = 0;
    size_t w = CVPixelBufferGetWidth(image), h = CVPixelBufferGetHeight(image);
    CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
    CVPixelBufferLockBaseAddress(shown, kCVPixelBufferLock_ReadOnly);
    const uint8_t *a = CVPixelBufferGetBaseAddress(image), *b = CVPixelBufferGetBaseAddress(shown);
    for (size_t y = 0; y < h; y++)
        for (size_t x = 0; x < w; x++) {
            double d = a[y * CVPixelBufferGetBytesPerRow(image) + 4 * x + 1] -
                       b[y * CVPixelBufferGetBytesPerRow(shown) + 4 * x + 1];
            sum += d * d;
        }
    CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
    CVPixelBufferUnlockBaseAddress(shown, kCVPixelBufferLock_ReadOnly);
    return 10 * log10(255. * 255. * w * h / MAX(sum, 1));
}

// How many pictures come, until there is none for this long.
static int arrivals(double seconds) {
    int count = 0;
    for (NSData *packet; (packet = next(seconds)); count++)
        decode(packet, encodesHEVC);
    return count;
}

static CMSampleBufferRef sampleOf(CVPixelBufferRef image, CMTime when) {
    CMSampleTimingInfo timing = {kCMTimeInvalid, when, kCMTimeInvalid};
    CMVideoFormatDescriptionRef format = NULL;
    CMSampleBufferRef sample = NULL;
    assert(!CMVideoFormatDescriptionCreateForImageBuffer(NULL, image, &format));
    assert(!CMSampleBufferCreateReadyWithImageBuffer(NULL, image, format, &timing, &sample));
    CFRelease(format);
    return sample;
}

static void change(CVPixelBufferRef image) {
    CMSampleBufferRef sample = sampleOf(image, CMClockGetTime(CMClockGetHostTimeClock()));
    submit(stream, sample, false);
    CFRelease(sample);
}

// The viewer's request comes after the first picture of a still window.
static void checkOpening(void) {
    CMTime now = CMClockGetTime(CMClockGetHostTimeClock());
    CFRelease(describe(encode(PICTURE_H264, 640, 400, false, now), false));
    CVPixelBufferRef image = paint(640, 400, false);
    dispatch_sync(encodeQueue, ^{
        keepOpening(image, 7);
    });
    CVPixelBufferRelease(image);
    selectPicture(PICTURE_HEVC);
    assert(arrivals(0.25) > 1 && shown);
    // Only then, and only once.
    selectPicture(PICTURE_H264);
    dispatch_sync(encodeQueue, ^{
        assert(settled && !opening);
    });
    assert(dispatch_semaphore_wait(arrived, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 5)));
}

static void clear(const char *what, int width, int pictures, double decibels, int most, double least) {
    if (pictures <= most && decibels >= least)
        return;
    printf("%s, %d wide: %d pictures with %.1f dB in the end\n", what, width, pictures, decibels);
    exit(1);
}

// ScreenCaptureKit has nothing to say about a window that keeps still. Its text
// must be as clear as can be anyway, and then it is quiet.
static void checkStill(void) {
    for (int picture = PICTURE_H264; picture <= PICTURE_HEVC_444; picture++)
        for (int w = 320; w <= 1280; w *= 4)
            for (int i = 0; i < 2; i++)
                @autoreleasepool {
                    wantedPicture = picture;
                    publishMapping(nil, w, w / 8 * 5);
                    CVPixelBufferRef image = page(w, w / 8 * 5, i, 0);
                    change(image);
                    int count = arrivals(0.25);
                    if (picture == PICTURE_H264)
                        clear("Text in H.264", w, count, likeness(image), 1, 30);
                    else
                        clear("Text in HEVC", w, count, likeness(image), 60, 39);
                    CVPixelBufferRelease(image);
                }
}

// Neither may it stay blurred on a slow network, where every picture is tiny.
static void checkSlowNetwork(void) {
    // Not the size of the last test, so that it begins with a keyframe.
    enum { W = 1200, H = 760 };

    feedback = initialRate(2);
    targetMbps = 2;
    wantedPicture = PICTURE_HEVC;
    publishMapping(nil, W, H);
    CVPixelBufferRef image = page(W, H, 5, 0);
    change(image);
    clear("A page at 2 Mbps", W, arrivals(0.25), likeness(image), 200, 31);
    double start = CACurrentMediaTime();
    for (int i = 1; i <= 40; i++) {
        CVPixelBufferRelease(image);
        image = page(W, H, 5, i * 12);
        [NSThread sleepForTimeInterval:MAX(0, start + i / 60. - CACurrentMediaTime())];
        change(image);
        arrivals(0);
    }
    clear("Scrolling at 2 Mbps", W, arrivals(0.25), likeness(image), 200, 33);
    CVPixelBufferRelease(image);
    feedback = initialRate(20);
}

static void replace(Class class, SEL name, id block) {
    Method method = class_getInstanceMethod(class, name);
    assert(method);
    method_setImplementation(method, imp_implementationWithBlock(block));
}

static void spin(double seconds) {
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:seconds]];
}

// Sometimes the stream only ever says that nothing has changed. macOS takes
// single pictures all the same, and the viewer gets these until it has more.
static void checkBorrowing(void) {
    enum { W = 1000, H = 600 };

    typedef void (^Done)(CMSampleBufferRef, NSError *);
    __block int asked = 0;
    __block Done late = nil;
    __block bool refused = true, slow = false;
    CVPixelBufferRef image = page(W, H, 9, 0);
    __block SCContentFilter *filter = (id)[NSObject new];
    // None of this may reach the real one.
    Class type = SCStream.class;
    replace(type, @selector(initWithFilter:configuration:delegate:), ^id(id one) {
        return one;
    });
    replace(type, @selector(addStreamOutput:type:sampleHandlerQueue:error:), ^{
        return YES;
    });
    replace(type, @selector(startCaptureWithCompletionHandler:), ^(id one, void (^done)(NSError *)) {
        (void)one;
        done(nil);
    });
    replace(type, @selector(updateConfiguration:completionHandler:),
            ^(id one, id what, void (^done)(NSError *)) {
                (void)one, (void)what;
                done(nil);
            });
    replace(type, @selector(updateContentFilter:completionHandler:),
            ^(id one, id what, void (^done)(NSError *)) {
                (void)one, (void)what;
                done(nil);
            });
    replace(object_getClass(SCScreenshotManager.class),
            @selector(captureSampleBufferWithFilter:configuration:completionHandler:),
            ^(id one, SCContentFilter *of, SCStreamConfiguration *how, Done done) {
                (void)one;
                assert(of == filter && how == config);
                asked++;
                if (slow) {
                    late = done;
                    return;
                }
                // Its own time says nothing about where the window was.
                CMSampleBufferRef sample = refused ? NULL : sampleOf(image, kCMTimeZero);
                done(sample, nil);
                if (sample)
                    CFRelease(sample);
            });
    wantedPicture = PICTURE_HEVC;
    config = [SCStreamConfiguration new];
    config.width = requestedWidth = W;
    config.height = requestedHeight = H;
    pictured = true;
    beginCapture(filter);
    // Most of the time there is no need.
    spin(PATIENCE_MS * 0.6e-3);
    assert(!asked && !next(0));
    // It asks again if there is none, and also after there was one.
    spin(0.8);
    assert(asked > 1 && !next(0));
    refused = false;
    spin(0.5);
    assert(arrivals(0.1) && likeness(image) > 30);
    // A dialog has opened, and belongs in the picture.
    int before = asked;
    filter = (id)[NSObject new];
    updateGroup(filter, CGRectMake(0, 0, W, H));
    spin(0.5);
    assert(asked > before && arrivals(0.1));
    // One that arrives after the first of the stream shows how it was before.
    slow = true;
    spin(0.5);
    assert(late);
    change(image);
    assert(arrivals(0.25));
    CMSampleBufferRef sample = sampleOf(image, kCMTimeZero);
    late(sample, nil);
    CFRelease(sample);
    assert(!arrivals(0.25));
    before = asked;
    spin(0.5);
    assert(asked == before);
    // Neither does it go on for a stream that has ended.
    @synchronized(encodeQueue) {
        pictured = false;
    }
    borrowPicture((id)[NSObject new], 0);
    assert(asked == before);
    stream = nil;
    CVPixelBufferRelease(image);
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
        packets = [NSMutableArray array];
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
        encodeQueue = dispatch_queue_create("encoder", DISPATCH_QUEUE_SERIAL);
        checkOpening();
        checkStill();
        checkBorrowing();
        checkRate();
        checkSlowNetwork();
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
