#pragma once
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// Both ends run on little-endian machines, but binary fields are network order.
enum { MAX_DIMENSION = 4096, MAX_CURSOR = 128, MAX_PACKET = 32000000 };

enum { AUDIO_RATE = 48000, AUDIO_FRAMES = 960, MAX_OPUS = 1275 };

enum { SHIFT = 1, CONTROL = 2, OPTION = 4, COMMAND = 8 };

enum { CLIP_TEXT = 1, CLIP_IMAGE = 2, CLIP_CONCEALED = 4 };

// How the Mac compresses its picture, from what everyone can show to the sharpest.
enum { PICTURE_H264 = 0, PICTURE_HEVC = 1, PICTURE_HEVC_444 = 2 };

#define PORTAL_TAG(a, b, c, d)                                                                      \
    (((uint32_t)(uint8_t)(a) << 24) | ((uint32_t)(uint8_t)(b) << 16) |                             \
     ((uint32_t)(uint8_t)(c) << 8) | (uint32_t)(uint8_t)(d))

enum {
    RECORD_CURSOR = PORTAL_TAG('C', 'U', 'R', '2'),
    RECORD_END = PORTAL_TAG('E', 'N', 'D', '2'),
    RECORD_NAK = PORTAL_TAG('N', 'A', 'K', '2'),
    RECORD_BLOCKED = PORTAL_TAG('b', 'l', 'k', '2'),
    RECORD_CHILD_WINDOW = PORTAL_TAG('w', 'i', 'n', '2'),
    RECORD_KEPT = PORTAL_TAG('k', 'p', 't', '2'),
    RECORD_WANTED = PORTAL_TAG('a', 's', 'k', '2'),
    RECORD_CARET = PORTAL_TAG('c', 'a', 'r', '2'),
    RECORD_AWAKE = PORTAL_TAG('a', 'w', 'k', '2'),
    RECORD_TITLE = PORTAL_TAG('t', 't', 'l', '2'),
    RECORD_MENU = PORTAL_TAG('m', 'n', 'u', '2'),
    RECORD_FILES = PORTAL_TAG('f', 'i', 'l', '2'),
};

// Why Linux doesn't get something. KEPT_NOTHING says that there is nothing, and
// KEPT_VISITOR that it was copied on another device of the same person.
enum { KEPT_HERE = 0, KEPT_TOO_LARGE = 1, KEPT_FOLDER = 2, KEPT_NOTHING = 3, KEPT_VISITOR = 4 };

// What a menu record starts with, and the state of a row in it.
enum { MENU_BEGIN = 1, MENU_END = 2 };

enum { MENU_ENABLED = 1, MENU_LEADS = 2, MENU_MARKED = 4 };
