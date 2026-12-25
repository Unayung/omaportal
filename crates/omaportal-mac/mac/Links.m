// An app of its own inside Omaportal.app. As the Mac's default browser, it
// hands a link to the session that mirrors the app it was opened in. Every
// other link goes on to the browser that was the default before.
#import <AppKit/AppKit.h>
#include <dirent.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>

enum { LONGEST = 8 * 1024 };

static NSString *const Browser = @"browser";
static NSString *const Safari = @"com.apple.Safari";

// Pages of this Mac, and sign-ins that return to one of its apps.
static bool belongsHere(NSURLComponents *link, int depth) {
    NSString *scheme = link.scheme.lowercaseString, *host = link.host.lowercaseString;
    if (![@[ @"http", @"https" ] containsObject:scheme ?: @""] || !host.length)
        return true;
    if ([@[ @"localhost", @"::1", @"[::1]", @"0.0.0.0" ] containsObject:host] ||
        [host hasSuffix:@".localhost"] || [host hasPrefix:@"127."])
        return true;
    for (NSURLQueryItem *item in link.queryItems) {
        // Where the page goes next is often an address in the address.
        NSURLComponents *next =
            [item.value containsString:@":/"] ? [NSURLComponents componentsWithString:item.value] : nil;
        if (next.scheme && depth < 4 && belongsHere(next, depth + 1))
            return true;
    }
    return false;
}

static bool asks(const char *path, NSData *request) {
    struct sockaddr_un address = {.sun_family = AF_UNIX};
    if (strlcpy(address.sun_path, path, sizeof address.sun_path) >= sizeof address.sun_path)
        return false;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    struct timeval patience = {.tv_sec = 1};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &patience, sizeof patience);
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &patience, sizeof patience);
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &(int){1}, sizeof(int));
    char answer = 0;
    if (!connect(fd, (struct sockaddr *)&address, sizeof address)) {
        if (write(fd, request.bytes, request.length) == (ssize_t)request.length)
            read(fd, &answer, 1);
    } else if (errno == ECONNREFUSED) {
        // That session ended without a goodbye.
        unlink(path);
    }
    close(fd);
    return answer == '1';
}

// Only a session that mirrors the sender, and is in use, takes the link.
static bool taken(const char *folder, pid_t sender, NSURL *link) {
    NSData *request = [[NSString stringWithFormat:@"%d %@\n", sender, link.absoluteString]
        dataUsingEncoding:NSASCIIStringEncoding];
    struct stat info;
    if (sender <= 0 || !request || request.length > LONGEST || lstat(folder, &info) ||
        !S_ISDIR(info.st_mode) || info.st_uid != geteuid() || info.st_mode & 077)
        return false;
    DIR *entries = opendir(folder);
    bool done = false;
    for (struct dirent *entry; !done && entries && (entry = readdir(entries));) {
        char path[PATH_MAX];
        if (!strncmp(entry->d_name, "link-", 5) &&
            snprintf(path, sizeof path, "%s/%s", folder, entry->d_name) < (int)sizeof path)
            done = asks(path, request);
    }
    if (entries)
        closedir(entries);
    return done;
}

static NSURL *formerBrowser(void) {
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    NSString *name = [NSUserDefaults.standardUserDefaults stringForKey:Browser];
    return (name ? [workspace URLForApplicationWithBundleIdentifier:name] : nil)
               ?: [workspace URLForApplicationWithBundleIdentifier:Safari];
}

static void openHere(NSURL *link, void (^then)(void)) {
    NSURL *browser = formerBrowser();
    if (!link || !browser)
        return then();
    [NSWorkspace.sharedWorkspace openURLs:@[ link ]
                     withApplicationAtURL:browser
                            configuration:NSWorkspaceOpenConfiguration.configuration
                        completionHandler:^(NSRunningApplication *app __unused, NSError *error) {
                            if (error)
                                NSLog(@"Could not open a link: %@", error.localizedDescription);
                            then();
                        }];
}

static NSURL *opens(NSString *scheme) {
    NSURL *page = [NSURL URLWithString:[scheme stringByAppendingString:@"://example.com"]];
    return [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:page];
}

static bool own(NSURL *app) {
    return app &&
           [[NSBundle bundleWithURL:app].bundleIdentifier isEqual:NSBundle.mainBundle.bundleIdentifier];
}

// The app for http and the one for https can differ, so look at each. macOS
// asks on its screen before it changes the default browser, and one answer is
// good for both.
static void become(bool standard, void (^then)(bool)) {
    NSURL *http = opens(@"http"), *https = opens(@"https");
    NSURL *former = own(https) ? http : https;
    NSString *name = former && !own(former) ? [NSBundle bundleWithURL:former].bundleIdentifier : nil;
    if (standard && name)
        [NSUserDefaults.standardUserDefaults setObject:name forKey:Browser];
    NSURL *app = standard ? NSBundle.mainBundle.bundleURL : formerBrowser();
    void (^change)(NSString *, NSURL *, void (^)(bool)) =
        ^(NSString *scheme, NSURL *to, void (^next)(bool)) {
            if (own(opens(scheme)) == own(to))
                return next(true);
            [NSWorkspace.sharedWorkspace setDefaultApplicationAtURL:to
                                               toOpenURLsWithScheme:scheme
                                                  completionHandler:^(NSError *error) {
                                                      next(!error);
                                                  }];
        };
    change(@"http", app, ^(bool done) {
        if (!done)
            return then(false);
        change(@"https", app, ^(bool also) {
            if (also || !http)
                return then(also);
            // Not by halves.
            change(@"http", http, ^(bool undone __unused) {
                then(false);
            });
        });
    });
}

@interface Links : NSObject <NSApplicationDelegate>
@end

@implementation Links

- (void)applicationWillFinishLaunching:(NSNotification *)notification {
    [NSAppleEventManager.sharedAppleEventManager setEventHandler:self
                                                     andSelector:@selector(open:reply:)
                                                   forEventClass:kInternetEventClass
                                                      andEventID:kAEGetURL];
    [self wait];
}

- (void)open:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    [self wait];
    NSString *text = [event paramDescriptorForKeyword:keyDirectObject].stringValue;
    NSURL *link = text ? [NSURL URLWithString:text] : nil;
    pid_t sender = [event attributeDescriptorForKeyword:keySenderPIDAttr].int32Value;
    NSURLComponents *parts =
        link ? [NSURLComponents componentsWithURL:link resolvingAgainstBaseURL:YES] : nil;
    char folder[40];
    snprintf(folder, sizeof folder, "/tmp/omaportal-%u", geteuid());
    if (!parts || belongsHere(parts, 0) || !taken(folder, sender, link))
        openHere(link, ^{
                 });
}

// The next link starts it again, and by then it may be a newer version.
- (void)wait {
    [NSObject cancelPreviousPerformRequestsWithTarget:NSApp selector:@selector(terminate:) object:nil];
    [NSApp performSelector:@selector(terminate:) withObject:nil afterDelay:600];
}

@end

int main(int argc, char **argv) {
    @autoreleasepool {
        NSString *task = argc > 1 ? @(argv[1]) : @"";
        NSApplication *app = NSApplication.sharedApplication;
        Links *links = [Links new];
        if ([task isEqual:@"on"] || [task isEqual:@"off"])
            become([task isEqual:@"on"], ^(bool done) {
                exit(!done);
            });
        else if ([task isEqual:@"here"] && argc > 2)
            openHere([NSURL URLWithString:@(argv[2])], ^{
                exit(0);
            });
        else
            app.delegate = links;
        [app run];
    }
    return 0;
}
