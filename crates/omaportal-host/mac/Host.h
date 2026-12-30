#pragma once
#import "Bridge.h"
#import "../../omaportal-proto/protocol.h"
#import <Cocoa/Cocoa.h>
#import <CoreMedia/CoreMedia.h>

// Before anything else that needs AppKit.
void becomeApp(void);
// Only streaming processes use the session socket. Queries have independent replies.
void sendGreeting(int width, int height, bool allowed, CGSize points);
void startReader(CGDirectDisplayID screen, bool allowed);
CGDirectDisplayID onlineMainDisplay(void);
CGDirectDisplayID createWindowStage(int pixelW, int pixelH);
bool isWindowStage(CGDirectDisplayID display);
NSScreen *screenForDisplay(CGDirectDisplayID displayID);
NSString *cleanTextField(NSString *value);
// Apps that people keep secrets in are never shown, and neither is this one.
bool shareable(NSString *name, NSString *bundle);
// Bundle identifiers by the names of running apps, or of all installed ones.
NSDictionary<NSString *, NSString *> *appNames(bool installed);
void sendPacket(NSData *packet);
_Noreturn void fail(NSString *message);
void watchCursor(BOOL benchmark, CGDirectDisplayID screen);
// Zero stands for whichever app is in front.
void watchAwake(pid_t app);
bool prepareAudio(void);
void captureAudio(CMSampleBufferRef sample);
void startVideo(CGDirectDisplayID screen, int width, int height, int mbps, BOOL showCursor, BOOL audio);
void resizeCapture(int width, int height);

@class SCWindow, SCContentFilter;
void updateGroup(SCContentFilter *filter, CGRect source);
void startWindow(SCWindow *target, int rate, bool allowed);
void startWindowVideo(SCWindow *target, int width, int height, int rate, bool showCursor);
void trackWindow(void);
void restoreWindow(void);
bool resizeWindow(int w, int h, double density);
CGRect inputBounds(CGDirectDisplayID display);
CGPoint keepOffEdges(CGPoint point);
// The kind w stands for more of a scroll that was delivered as W before.
bool deliverInput(CGEventRef event, uint8_t kind, bool down);
// The phase is one of CGScrollPhase, or 0 for a wheel. At the end of a gesture,
// up and left are its speed in points per second.
bool scroll(CGPoint point, int up, int left, int phase, CGEventFlags flags);
void stopCoasting(void);
bool sessionLocked(void);
// The AppKit thread is busy until the reader hands over the Linux clipboard, or
// refuses to.
bool linuxWanted(void);
void refuseClipboard(void);
// Nothing may stay behind that only this process can keep.
void withdrawClipboard(void);
// The app of the mirrored window, or the one in front on a desktop.
pid_t mirroredApp(void);
// An app takes the front from another one for a mirror, now or in a moment.
void noteFront(pid_t app, pid_t before);
void takeFront(pid_t app);
// Before what a viewer does in its mirror reaches the app.
void useFront(void);
// At the start and at the end of a session.
void shareFront(pid_t app);
void restoreFront(pid_t app);
