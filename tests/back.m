// Which app is in front of a Mac after a mirror. No real one comes there: these only
// pretend, and so do the clock and whoever uses the Mac.
#import "../crates/omaportal-host/mac/Host.h"
#import <QuartzCore/QuartzCore.h>
#include <assert.h>

enum { FINDER = 1, MAIL, NOTES, SAFARI };

static double clockNow, touched;
static pid_t front, gone;
static NSString *folder;

@interface App : NSObject
@property pid_t processIdentifier;
@end
@implementation App

+ (App *)runningApplicationWithProcessIdentifier:(pid_t)pid {
    App *app = pid > 0 && pid != gone ? [App new] : nil;
    app.processIdentifier = pid;
    return app;
}

- (BOOL)activateWithOptions:(NSUInteger)options {
    front = self.processIdentifier;
    return !options;
}

@end

@interface Workspace : NSObject
@property(class, readonly) Workspace *sharedWorkspace;
@property(readonly) App *frontmostApplication;
@end
@implementation Workspace

+ (Workspace *)sharedWorkspace {
    return [Workspace new];
}

- (App *)frontmostApplication {
    return [App runningApplicationWithProcessIdentifier:front];
}

@end

static void makeFolder(void) {
    folder = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    assert([NSFileManager.defaultManager createDirectoryAtPath:folder
                                   withIntermediateDirectories:NO
                                                    attributes:nil
                                                         error:nil]);
}

#define NSRunningApplication App
#define NSWorkspace Workspace
#define NSTemporaryDirectory() folder
#define CACurrentMediaTime() clockNow
#define CGEventSourceSecondsSinceLastEventType(state, type) (clockNow - touched)
#include "../crates/omaportal-host/mac/Front.m"

static void begin(void) {
    memset(shared(), 0, sizeof(Front));
    clockNow += 1000;
    front = FINDER;
    gone = 0;
}

// Somebody opens a mirror of this app and clicks into it.
static void mirror(pid_t app) {
    shareFront(app);
    clockNow++;
    takeFront(app);
    assert(front == app);
    // The click itself, which macOS counts as input.
    useFront();
    touched = clockNow + 0.01;
    clockNow++;
}

static pid_t after(pid_t app) {
    clockNow++;
    restoreFront(app);
    return front;
}

// The process of another session, until this one hangs up.
static int another(pid_t app, pid_t *process) {
    int ready[2], over[2];
    char byte = 0;
    assert(!pipe(ready) && !pipe(over));
    *process = fork();
    if (!*process) {
        close(over[1]);
        shareFront(app);
        write(ready[1], &byte, 1);
        read(over[0], &byte, 1);
        _exit(0);
    }
    assert(read(ready[0], &byte, 1) == 1);
    close(ready[0]), close(ready[1]), close(over[0]);
    return over[1];
}

int main(void) {
    @autoreleasepool {
        makeFolder();
        begin();
        mirror(MAIL);
        assert(after(MAIL) == FINDER);
        // Once is enough.
        front = MAIL;
        assert(after(MAIL) == MAIL);

        // It was in front already, or nobody clicked into the mirror.
        begin();
        front = MAIL;
        mirror(MAIL);
        assert(after(MAIL) == MAIL);
        begin();
        shareFront(MAIL);
        assert(after(MAIL) == FINDER);

        // An app that couldn't open, or that comes from nowhere.
        begin();
        mirror(MAIL);
        noteFront(0, MAIL);
        assert(after(MAIL) == FINDER);
        begin();
        noteFront(MAIL, 0);
        front = MAIL;
        assert(after(MAIL) == MAIL);

        // Two mirrors that take the front from each other, whichever ends first.
        begin();
        mirror(MAIL);
        mirror(NOTES);
        assert(after(MAIL) == NOTES && after(NOTES) == FINDER);
        begin();
        mirror(MAIL);
        mirror(NOTES);
        mirror(MAIL);
        assert(after(NOTES) == MAIL && after(MAIL) == FINDER);
        // One of them is the app that had it at first.
        begin();
        mirror(MAIL);
        mirror(FINDER);
        assert(after(FINDER) == FINDER && after(MAIL) == FINDER);

        // Somebody at the Mac chose another app, or goes on with this one.
        begin();
        mirror(MAIL);
        front = SAFARI;
        assert(after(MAIL) == SAFARI);
        for (int i = 0; i < 2; i++) {
            begin();
            mirror(MAIL);
            touched = clockNow + 10;
            clockNow += 20;
            // Even if the mirror is used again later.
            if (i)
                useFront();
            assert(after(MAIL) == MAIL);
        }
        begin();
        mirror(MAIL);
        touched = clockNow + 10;
        clockNow += 20;
        mirror(NOTES);
        assert(after(NOTES) == MAIL && after(MAIL) == MAIL);
        // The next mirror takes it from there, and not from the one long before.
        begin();
        mirror(MAIL);
        assert(after(MAIL) == FINDER);
        front = MAIL;
        mirror(NOTES);
        assert(after(NOTES) == MAIL);

        // The app from before has quit.
        begin();
        mirror(MAIL);
        gone = FINDER;
        assert(after(MAIL) == MAIL);

        // Another window of the app still has a mirror.
        begin();
        mirror(MAIL);
        pid_t process;
        int line = another(MAIL, &process);
        assert(after(MAIL) == MAIL);
        close(line);
        waitpid(process, NULL, 0);
        assert(after(MAIL) == FINDER);
        // That of another app doesn't matter.
        begin();
        mirror(MAIL);
        line = another(NOTES, &process);
        assert(after(MAIL) == FINDER);
        close(line);
        waitpid(process, NULL, 0);

        // The mirror comes back soon after its connection broke, but not to take the
        // front from anybody.
        begin();
        mirror(MAIL);
        assert(after(MAIL) == FINDER);
        clockNow += 10;
        shareFront(NOTES);
        assert(front == FINDER);
        shareFront(MAIL);
        assert(front == MAIL && after(MAIL) == FINDER);
        touched = clockNow + 5;
        clockNow += 10;
        shareFront(MAIL);
        assert(front == FINDER);
        for (int i = 0; i < 2; i++) {
            begin();
            mirror(MAIL);
            assert(after(MAIL) == FINDER);
            front = i ? FINDER : SAFARI;
            clockNow += i ? 100 : 10;
            shareFront(MAIL);
            assert(front == (i ? FINDER : SAFARI));
        }

        // macOS has deleted the file, and a new mirror starts another one. The process that
        // opened the app is older.
        begin();
        NSString *path = [folder stringByAppendingPathComponent:@"io.github.unayung.omaportal.front"];
        assert([NSFileManager.defaultManager removeItemAtPath:path error:nil]);
        noteFront(MAIL, FINDER);
        NSData *data = [NSData dataWithContentsOfFile:path];
        const Front *now = data.bytes;
        assert(data.length == sizeof *now && now->app == MAIL && now->before == FINDER);
        front = MAIL;
        shareFront(MAIL);
        assert(after(MAIL) == FINDER);
        assert([NSFileManager.defaultManager removeItemAtPath:folder error:nil]);
    }
    return 0;
}
