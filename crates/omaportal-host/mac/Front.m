// A mirror brings its app to the front of this Mac once somebody clicks into it over
// there. When the last mirror of the app ends, the one from before gets the front back.
#import "Host.h"
#import <QuartzCore/QuartzCore.h>
#include <fcntl.h>
#include <os/lock.h>
#include <stdatomic.h>
#include <sys/mman.h>
#include <sys/stat.h>

// All sessions share this, since a mirror can take the front from the app of another.
// Times are those of CACurrentMediaTime.
typedef struct {
    // The app that came to the front for a mirror last, and the one to give it back to.
    _Atomic(pid_t) app, before;
    // When a viewer last used its mirror, and when the front went back. Zero until then.
    _Atomic(double) used, returned;
} Front;

static int file = -1;

static Front *shared(void) {
    static Front own, *front = &own;
    static os_unfair_lock turn = OS_UNFAIR_LOCK_INIT;
    os_unfair_lock_lock(&turn);
    // macOS deletes the file after three days without use, and the process that opens apps
    // can be older than that. A new mirror would start another one.
    struct stat now;
    if (file < 0 || fstat(file, &now) || !now.st_nlink) {
        close(file);
        NSString *path =
            [NSTemporaryDirectory() stringByAppendingPathComponent:@"io.github.unayung.omaportal.front"];
        file = open(path.fileSystemRepresentation, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
        void *map = MAP_FAILED;
        if (file >= 0 && !ftruncate(file, sizeof own))
            map = mmap(NULL, sizeof own, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
        if (map != MAP_FAILED)
            front = map;
    }
    os_unfair_lock_unlock(&turn);
    return front;
}

// Each session holds a lock on the byte with the number of its app, as long as it lives.
static bool lock(pid_t app, int command, short kind) {
    struct flock byte = {.l_start = app, .l_len = 1, .l_type = kind, .l_whence = SEEK_SET};
    return !fcntl(file, command, &byte) && (command != F_GETLK || byte.l_type == F_UNLCK);
}

// Whether somebody has used this Mac itself since then. What a viewer did counts as well,
// and macOS may take a moment to count it.
static bool touchedSince(double time) {
    double idle =
        CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState, kCGAnyInputEventType);
    return CACurrentMediaTime() - idle > time + 0.5;
}

static pid_t inFront(void) { return NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier; }

static bool activate(pid_t app) {
    return [[NSRunningApplication runningApplicationWithProcessIdentifier:app] activateWithOptions:0];
}

void noteFront(pid_t app, pid_t before) {
    if (app <= 0)
        return;
    useFront();
    Front *front = shared();
    // If that one is only there for a mirror, somebody else is to get it back.
    if (front->returned || before != front->app)
        front->before = before;
    front->app = app;
    front->returned = 0;
}

void takeFront(pid_t app) {
    noteFront(app, inFront());
    activate(app);
}

void useFront(void) {
    Front *front = shared();
    // Whoever has used the Mac itself wants what is in front there now.
    if (touchedSince(front->used))
        front->app = 0;
    front->used = CACurrentMediaTime();
}

void shareFront(pid_t app) {
    Front *front = shared();
    lock(app, F_SETLK, F_RDLCK);
    // The session before this one may only have lost its connection. Without the front,
    // the app wouldn't scroll or paste until the next click.
    double returned = front->returned;
    if (returned && CACurrentMediaTime() - returned < 60 && app == front->app &&
        inFront() == front->before && !touchedSince(returned))
        takeFront(app);
}

void restoreFront(pid_t app) {
    Front *front = shared();
    lock(app, F_SETLK, F_UNLCK);
    useFront();
    if (app != inFront() || app != front->app || front->returned || !lock(app, F_GETLK, F_WRLCK))
        return;
    if (activate(front->before))
        front->returned = CACurrentMediaTime();
}
