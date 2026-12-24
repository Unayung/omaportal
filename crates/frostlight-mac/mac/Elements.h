#pragma once

#import <ApplicationServices/ApplicationServices.h>
#import <Foundation/Foundation.h>

// Accessibility's view of another app. Every question is a round trip to it,
// so ask for several attributes at once.
static inline NSArray *values(id element, NSArray *names) {
    CFArrayRef found = NULL;
    AXUIElementCopyMultipleAttributeValues((__bridge AXUIElementRef)element, (__bridge CFArrayRef)names,
                                           0, &found);
    return CFBridgingRelease(found);
}

// What an element lacks comes as an error value in its place.
static inline id value(NSArray *values, NSUInteger index, Class kind) {
    id found = index < values.count ? values[index] : nil;
    return [found isKindOfClass:kind] ? found : nil;
}
