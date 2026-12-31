/*
 * OpenFayth iOS 27 entry point (ARM64, Apple Metal, no JIT).
 * - UIWindowScene lifecycle delegate required by iOS 27 SDK (paired with ios/sdl2-uikit-scenes.patch).
 * - Launches Rust SDL_main through SDL_UIKitRunApp.
 * - Provides a clean multi-touch virtual gamepad overlay that hides automatically when a physical
 *   MFi / GameSir G8 Plus / DualSense controller is connected.
 */

#import <AVFoundation/AVFoundation.h>
#import <GameController/GameController.h>
#import <UIKit/UIKit.h>

#include <math.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define SDL_MAIN_HANDLED
#include "SDL.h"
#include "SDL_main.h"

/* Rust entry points exported by libmain.a */
extern int SDL_main(int argc, char *argv[]);
extern void openfayth_ios_set_paused(int paused);

/* PS2 button bitmasks matching crates/ps2-rt/src/frontend.rs */
enum {
    OF_BTN_SELECT   = 1u << 0,
    OF_BTN_L3       = 1u << 1,
    OF_BTN_R3       = 1u << 2,
    OF_BTN_START    = 1u << 3,
    OF_BTN_UP       = 1u << 4,
    OF_BTN_RIGHT    = 1u << 5,
    OF_BTN_DOWN     = 1u << 6,
    OF_BTN_LEFT     = 1u << 7,
    OF_BTN_L2       = 1u << 8,
    OF_BTN_R2       = 1u << 9,
    OF_BTN_L1       = 1u << 10,
    OF_BTN_R1       = 1u << 11,
    OF_BTN_TRIANGLE = 1u << 12,
    OF_BTN_CIRCLE   = 1u << 13,
    OF_BTN_CROSS    = 1u << 14,
    OF_BTN_SQUARE   = 1u << 15,
};

static _Atomic uint16_t g_touch_buttons = 0;
static _Atomic int g_touch_stick_active = 0;
static _Atomic uint8_t g_touch_stick_x = 0x80;
static _Atomic uint8_t g_touch_stick_y = 0x80;
static _Atomic int g_menu_requested = 0;
static _Atomic int g_scene_connected = 0;
static char g_docs_path[PATH_MAX] = {0};

typedef struct {
    const char *label;
    uint16_t mask;
    CGRect frame;
    BOOL is_pill;
} OFTouchButton;

#define OF_MAX_BUTTONS 12
#define OF_MAX_TOUCHES 10

@interface OpenFaythTouchOverlay : UIView
@property (nonatomic, assign) BOOL gamepadConnected;
@property (nonatomic, assign) BOOL userForcedVisible;
@property (nonatomic, assign) BOOL controlsVisible;
- (void)refreshVisibility;
@end

@implementation OpenFaythTouchOverlay {
    OFTouchButton _buttons[OF_MAX_BUTTONS];
    int _buttonCount;
    CGRect _stickZone;
    CGPoint _stickCenter;
    CGPoint _stickKnob;
    CGFloat _stickRadius;
    UITouch *_stickTouch;
    UITouch *_activeTouches[OF_MAX_TOUCHES];
    uint16_t _activeMasks[OF_MAX_TOUCHES];
    CGRect _toggleRect;
    CGRect _menuRect;
}

- (instancetype)initWithFrame:(CGRect)frame {
    self = [super initWithFrame:frame];
    if (self) {
        self.backgroundColor = [UIColor clearColor];
        self.opaque = NO;
        self.multipleTouchEnabled = YES;
        self.userInteractionEnabled = YES;
        self.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        _controlsVisible = YES;
        _stickKnob = CGPointZero;
        [[NSNotificationCenter defaultCenter] addObserver:self
                                                 selector:@selector(controllerChanged:)
                                                     name:GCControllerDidConnectNotification
                                                   object:nil];
        [[NSNotificationCenter defaultCenter] addObserver:self
                                                 selector:@selector(controllerChanged:)
                                                     name:GCControllerDidDisconnectNotification
                                                   object:nil];
        [self updateLayoutForBounds:frame];
        [self refreshVisibility];
    }
    return self;
}

- (void)dealloc {
    [[NSNotificationCenter defaultCenter] removeObserver:self];
}

- (void)controllerChanged:(NSNotification *)note {
    (void)note;
    dispatch_async(dispatch_get_main_queue(), ^{
        [self refreshVisibility];
    });
}

- (BOOL)hasAnyController {
    return self.gamepadConnected || ([GCController controllers].count > 0);
}

- (void)refreshVisibility {
    BOOL shouldShow = self.userForcedVisible || ![self hasAnyController];
    self.controlsVisible = shouldShow;
    if (!shouldShow) {
        [self clearAllInputs];
    }
    [self setNeedsDisplay];
}

- (void)clearAllInputs {
    _stickTouch = nil;
    for (int i = 0; i < OF_MAX_TOUCHES; i++) {
        _activeTouches[i] = nil;
        _activeMasks[i] = 0;
    }
    atomic_store_explicit(&g_touch_buttons, 0, memory_order_relaxed);
    atomic_store_explicit(&g_touch_stick_active, 0, memory_order_relaxed);
    atomic_store_explicit(&g_touch_stick_x, 0x80, memory_order_relaxed);
    atomic_store_explicit(&g_touch_stick_y, 0x80, memory_order_relaxed);
}

- (void)layoutSubviews {
    [super layoutSubviews];
    [self updateLayoutForBounds:self.bounds];
    [self setNeedsDisplay];
}

- (void)updateLayoutForBounds:(CGRect)b {
    UIEdgeInsets safe = self.safeAreaInsets;
    CGFloat w = b.size.width;
    CGFloat h = b.size.height;
    if (w < 100 || h < 100) return;

    CGFloat left = MAX(safe.left * 0.72, 18.0);
    CGFloat right = w - MAX(safe.right * 0.72, 18.0);
    CGFloat bottom = h - MAX(safe.bottom, 10.0) - 10.0;
    CGFloat top = MAX(safe.top, 8.0) + 10.0;

    /* Keep all controls in the left/right side margins so the centered 4:3 game & subtitles stay completely clear. */
    CGFloat sw = 58.0, sh = 30.0;
    CGFloat pw = 66.0, ph = 26.0;

    /* Left virtual stick (lower-left margin) */
    _stickRadius = MIN(56.0, h * 0.14);
    _stickCenter = CGPointMake(left + _stickRadius + 8.0, bottom - _stickRadius - 6.0);
    _stickZone = CGRectMake(_stickCenter.x - _stickRadius * 1.25,
                            _stickCenter.y - _stickRadius * 1.25,
                            _stickRadius * 2.5,
                            _stickRadius * 2.5);
    if (_stickTouch == nil) {
        _stickKnob = _stickCenter;
    }

    /* Right face buttons diamond (PS2 layout: Triangle top, Circle right, Cross bottom, Square left) */
    CGFloat btn = MIN(46.0, h * 0.115);
    CGFloat spread = btn * 1.04;
    CGFloat cx = right - spread - btn * 0.5 - 4.0;
    CGFloat cy = bottom - spread - btn * 0.5 - 4.0;

    int idx = 0;
    _buttons[idx++] = (OFTouchButton){ "△", OF_BTN_TRIANGLE, CGRectMake(cx - btn/2, cy - spread - btn/2, btn, btn), NO };
    _buttons[idx++] = (OFTouchButton){ "○", OF_BTN_CIRCLE,   CGRectMake(cx + spread - btn/2, cy - btn/2, btn, btn), NO };
    _buttons[idx++] = (OFTouchButton){ "✕", OF_BTN_CROSS,    CGRectMake(cx - btn/2, cy + spread - btn/2, btn, btn), NO };
    _buttons[idx++] = (OFTouchButton){ "□", OF_BTN_SQUARE,   CGRectMake(cx - spread - btn/2, cy - btn/2, btn, btn), NO };

    /* Shoulders (top-left and top-right margins) */
    _buttons[idx++] = (OFTouchButton){ "L1", OF_BTN_L1, CGRectMake(left, top, sw, sh), YES };
    _buttons[idx++] = (OFTouchButton){ "L2", OF_BTN_L2, CGRectMake(left + sw + 8.0, top, sw, sh), YES };
    _buttons[idx++] = (OFTouchButton){ "R1", OF_BTN_R1, CGRectMake(right - sw, top, sw, sh), YES };
    _buttons[idx++] = (OFTouchButton){ "R2", OF_BTN_R2, CGRectMake(right - 2 * sw - 8.0, top, sw, sh), YES };

    /* SELECT (left margin under L1) and START (right margin under R1), clear of game subtitles */
    _buttons[idx++] = (OFTouchButton){ "SELECT", OF_BTN_SELECT, CGRectMake(left, top + sh + 10.0, pw, ph), YES };
    _buttons[idx++] = (OFTouchButton){ "START",  OF_BTN_START,  CGRectMake(right - pw, top + sh + 10.0, pw, ph), YES };

    _buttonCount = idx;

    /* Subtle PAD toggle pill tucked next to SELECT in the left margin, and MENU pill next to START in the right margin */
    _toggleRect = CGRectMake(left + pw + 8.0, top + sh + 10.0, 50.0, ph);
    _menuRect   = CGRectMake(right - pw - 58.0, top + sh + 10.0, 50.0, ph);
}

- (uint16_t)buttonMaskAtPoint:(CGPoint)pt {
    for (int i = 0; i < _buttonCount; i++) {
        CGRect hit = CGRectInset(_buttons[i].frame, -8.0, -8.0);
        if (CGRectContainsPoint(hit, pt)) {
            return _buttons[i].mask;
        }
    }
    return 0;
}

- (void)recomputeButtonMask {
    uint16_t mask = 0;
    for (int i = 0; i < OF_MAX_TOUCHES; i++) {
        if (_activeTouches[i] != nil) {
            mask |= _activeMasks[i];
        }
    }
    /* Mirror strong stick tilt to D-pad for menus/title screen usability */
    if (_stickTouch != nil) {
        CGFloat dx = (_stickKnob.x - _stickCenter.x) / MAX(_stickRadius, 1.0);
        CGFloat dy = (_stickKnob.y - _stickCenter.y) / MAX(_stickRadius, 1.0);
        if (dx < -0.55) mask |= OF_BTN_LEFT;
        if (dx >  0.55) mask |= OF_BTN_RIGHT;
        if (dy < -0.55) mask |= OF_BTN_UP;
        if (dy >  0.55) mask |= OF_BTN_DOWN;
    }
    atomic_store_explicit(&g_touch_buttons, mask, memory_order_relaxed);
}

- (void)updateStickWithPoint:(CGPoint)pt {
    CGFloat dx = pt.x - _stickCenter.x;
    CGFloat dy = pt.y - _stickCenter.y;
    CGFloat dist = hypot(dx, dy);
    if (dist > _stickRadius) {
        dx = dx * (_stickRadius / dist);
        dy = dy * (_stickRadius / dist);
    }
    _stickKnob = CGPointMake(_stickCenter.x + dx, _stickCenter.y + dy);
    double nx = dx / MAX(_stickRadius, 1.0);
    double ny = dy / MAX(_stickRadius, 1.0);
    int bx = (int)lrint(128.0 + nx * 127.0);
    int by = (int)lrint(128.0 + ny * 127.0);
    if (bx < 0) bx = 0; else if (bx > 255) bx = 255;
    if (by < 0) by = 0; else if (by > 255) by = 255;
    atomic_store_explicit(&g_touch_stick_x, (uint8_t)bx, memory_order_relaxed);
    atomic_store_explicit(&g_touch_stick_y, (uint8_t)by, memory_order_relaxed);
    atomic_store_explicit(&g_touch_stick_active, 1, memory_order_relaxed);
}

- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event {
    (void)event;
    if (CGRectContainsPoint(CGRectInset(_toggleRect, -8.0, -8.0), point)) {
        return self;
    }
    if (CGRectContainsPoint(CGRectInset(_menuRect, -8.0, -8.0), point)) {
        return self;
    }
    if (!self.controlsVisible) {
        return nil;
    }
    if (CGRectContainsPoint(_stickZone, point) || [self buttonMaskAtPoint:point] != 0) {
        return self;
    }
    return nil;
}

- (void)touchesBegan:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    (void)event;
    for (UITouch *t in touches) {
        CGPoint pt = [t locationInView:self];
        if (CGRectContainsPoint(CGRectInset(_toggleRect, -8.0, -8.0), pt)) {
            self.userForcedVisible = !self.controlsVisible;
            self.controlsVisible = !self.controlsVisible;
            if (!self.controlsVisible) {
                [self clearAllInputs];
            }
            [self setNeedsDisplay];
            continue;
        }
        if (CGRectContainsPoint(CGRectInset(_menuRect, -8.0, -8.0), pt)) {
            atomic_store_explicit(&g_menu_requested, 1, memory_order_relaxed);
            continue;
        }
        if (!self.controlsVisible) continue;
        if (_stickTouch == nil && CGRectContainsPoint(_stickZone, pt)) {
            _stickTouch = t;
            [self updateStickWithPoint:pt];
            continue;
        }
        uint16_t m = [self buttonMaskAtPoint:pt];
        if (m != 0) {
            for (int i = 0; i < OF_MAX_TOUCHES; i++) {
                if (_activeTouches[i] == nil) {
                    _activeTouches[i] = t;
                    _activeMasks[i] = m;
                    break;
                }
            }
        }
    }
    [self recomputeButtonMask];
    [self setNeedsDisplay];
}

- (void)touchesMoved:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    (void)event;
    if (!self.controlsVisible) return;
    for (UITouch *t in touches) {
        CGPoint pt = [t locationInView:self];
        if (t == _stickTouch) {
            [self updateStickWithPoint:pt];
            continue;
        }
        for (int i = 0; i < OF_MAX_TOUCHES; i++) {
            if (_activeTouches[i] == t) {
                _activeMasks[i] = [self buttonMaskAtPoint:pt];
                break;
            }
        }
    }
    [self recomputeButtonMask];
    [self setNeedsDisplay];
}

- (void)endTouches:(NSSet<UITouch *> *)touches {
    for (UITouch *t in touches) {
        if (t == _stickTouch) {
            _stickTouch = nil;
            _stickKnob = _stickCenter;
            atomic_store_explicit(&g_touch_stick_active, 0, memory_order_relaxed);
            atomic_store_explicit(&g_touch_stick_x, 0x80, memory_order_relaxed);
            atomic_store_explicit(&g_touch_stick_y, 0x80, memory_order_relaxed);
            continue;
        }
        for (int i = 0; i < OF_MAX_TOUCHES; i++) {
            if (_activeTouches[i] == t) {
                _activeTouches[i] = nil;
                _activeMasks[i] = 0;
                break;
            }
        }
    }
    [self recomputeButtonMask];
    [self setNeedsDisplay];
}

- (void)touchesEnded:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    (void)event;
    [self endTouches:touches];
}

- (void)touchesCancelled:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    (void)event;
    [self endTouches:touches];
}

- (void)drawRect:(CGRect)rect {
    (void)rect;
    CGContextRef ctx = UIGraphicsGetCurrentContext();
    if (!ctx) return;

    /* Subtle PAD toggle button at top center */
    UIBezierPath *togglePath = [UIBezierPath bezierPathWithRoundedRect:_toggleRect cornerRadius:12.0];
    [[UIColor colorWithWhite:0.08 alpha:0.30] setFill];
    [[UIColor colorWithWhite:1.0 alpha:0.25] setStroke];
    [togglePath fill];
    togglePath.lineWidth = 1.0;
    [togglePath stroke];

    NSDictionary *toggleAttrs = @{
        NSFontAttributeName: [UIFont systemFontOfSize:11.0 weight:UIFontWeightSemibold],
        NSForegroundColorAttributeName: [UIColor colorWithWhite:1.0 alpha:0.55],
    };
    NSString *toggleText = self.controlsVisible ? @"PAD" : @"PAD+";
    CGSize ts = [toggleText sizeWithAttributes:toggleAttrs];
    [toggleText drawAtPoint:CGPointMake(CGRectGetMidX(_toggleRect) - ts.width / 2.0,
                                        CGRectGetMidY(_toggleRect) - ts.height / 2.0)
             withAttributes:toggleAttrs];

    /* Subtle MENU pill in the right margin (opens OpenFayth save states & settings menu anytime) */
    UIBezierPath *menuPath = [UIBezierPath bezierPathWithRoundedRect:_menuRect cornerRadius:12.0];
    [[UIColor colorWithWhite:0.08 alpha:0.30] setFill];
    [[UIColor colorWithWhite:1.0 alpha:0.25] setStroke];
    [menuPath fill];
    menuPath.lineWidth = 1.0;
    [menuPath stroke];

    NSString *menuText = @"MENU";
    CGSize ms = [menuText sizeWithAttributes:toggleAttrs];
    [menuText drawAtPoint:CGPointMake(CGRectGetMidX(_menuRect) - ms.width / 2.0,
                                      CGRectGetMidY(_menuRect) - ms.height / 2.0)
           withAttributes:toggleAttrs];

    if (!self.controlsVisible) return;

    /* Draw left stick base and thumb knob */
    CGRect baseRect = CGRectMake(_stickCenter.x - _stickRadius, _stickCenter.y - _stickRadius,
                                 _stickRadius * 2.0, _stickRadius * 2.0);
    UIBezierPath *basePath = [UIBezierPath bezierPathWithOvalInRect:baseRect];
    [[UIColor colorWithWhite:0.10 alpha:0.28] setFill];
    [[UIColor colorWithWhite:1.0 alpha:0.32] setStroke];
    [basePath fill];
    basePath.lineWidth = 1.5;
    [basePath stroke];

    CGFloat knobR = _stickRadius * 0.42;
    CGRect knobRect = CGRectMake(_stickKnob.x - knobR, _stickKnob.y - knobR, knobR * 2.0, knobR * 2.0);
    UIBezierPath *knobPath = [UIBezierPath bezierPathWithOvalInRect:knobRect];
    [[UIColor colorWithWhite:1.0 alpha:(_stickTouch ? 0.50 : 0.30)] setFill];
    [knobPath fill];

    uint16_t pressed = atomic_load_explicit(&g_touch_buttons, memory_order_relaxed);
    NSDictionary *faceAttrs = @{
        NSFontAttributeName: [UIFont systemFontOfSize:19.0 weight:UIFontWeightBold],
        NSForegroundColorAttributeName: [UIColor colorWithWhite:1.0 alpha:0.85],
    };
    NSDictionary *pillAttrs = @{
        NSFontAttributeName: [UIFont systemFontOfSize:12.0 weight:UIFontWeightSemibold],
        NSForegroundColorAttributeName: [UIColor colorWithWhite:1.0 alpha:0.82],
    };

    for (int i = 0; i < _buttonCount; i++) {
        OFTouchButton b = _buttons[i];
        BOOL down = (pressed & b.mask) != 0;
        UIBezierPath *path = b.is_pill
            ? [UIBezierPath bezierPathWithRoundedRect:b.frame cornerRadius:b.frame.size.height * 0.45]
            : [UIBezierPath bezierPathWithOvalInRect:b.frame];
        [[UIColor colorWithWhite:(down ? 0.85 : 0.12) alpha:(down ? 0.45 : 0.30)] setFill];
        [[UIColor colorWithWhite:1.0 alpha:(down ? 0.75 : 0.35)] setStroke];
        [path fill];
        path.lineWidth = 1.5;
        [path stroke];

        NSString *s = [NSString stringWithUTF8String:b.label];
        NSDictionary *attrs = b.is_pill ? pillAttrs : faceAttrs;
        CGSize sz = [s sizeWithAttributes:attrs];
        [s drawAtPoint:CGPointMake(CGRectGetMidX(b.frame) - sz.width / 2.0,
                                   CGRectGetMidY(b.frame) - sz.height / 2.0)
        withAttributes:attrs];
    }
}

@end

static OpenFaythTouchOverlay *g_overlay = nil;

/* iOS 27 UIWindowScene delegate required by UIApplicationSceneManifest */
@interface OpenFaythSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (strong, nonatomic) UIWindow *window;
@end

@implementation OpenFaythSceneDelegate

- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)connectionOptions {
    (void)session;
    (void)connectionOptions;
    if ([scene isKindOfClass:[UIWindowScene class]]) {
        atomic_store_explicit(&g_scene_connected, 1, memory_order_release);
    }
}

- (void)sceneWillResignActive:(UIScene *)scene {
    (void)scene;
    openfayth_ios_set_paused(1);
}

- (void)sceneDidEnterBackground:(UIScene *)scene {
    (void)scene;
    openfayth_ios_set_paused(1);
}

- (void)sceneDidBecomeActive:(UIScene *)scene {
    (void)scene;
    openfayth_ios_set_paused(0);
}

@end

static UIWindow *find_active_sdl_window(void) {
    for (UIScene *scene in [UIApplication sharedApplication].connectedScenes) {
        if (![scene isKindOfClass:[UIWindowScene class]]) continue;
        UIWindowScene *ws = (UIWindowScene *)scene;
        for (UIWindow *win in ws.windows) {
            if (win.isKeyWindow) return win;
        }
        if (ws.windows.count > 0) return ws.windows.firstObject;
    }
    return nil;
}

/* --- C FFI helpers called by Rust (game/ffx-play/src/main.rs) --- */

const char *openfayth_ios_documents_dir(void) {
    if (g_docs_path[0] == '\0') {
        NSArray<NSString *> *paths = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES);
        NSString *docs = paths.firstObject ?: NSTemporaryDirectory();
        strlcpy(g_docs_path, docs.fileSystemRepresentation, sizeof(g_docs_path));
    }
    return g_docs_path;
}

void openfayth_ios_wait_for_scene(void) {
    if (atomic_load_explicit(&g_scene_connected, memory_order_acquire)) {
        return;
    }
    CFTimeInterval deadline = CFAbsoluteTimeGetCurrent() + 3.0;
    while (CFAbsoluteTimeGetCurrent() < deadline) {
        for (UIScene *scene in [UIApplication sharedApplication].connectedScenes) {
            if ([scene isKindOfClass:[UIWindowScene class]]) {
                atomic_store_explicit(&g_scene_connected, 1, memory_order_release);
                return;
            }
        }
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, false);
    }
}

void openfayth_ios_attach_touch_overlay(void) {
    [UIApplication sharedApplication].idleTimerDisabled = YES;
    UIWindow *win = find_active_sdl_window();
    if (!win) return;
    if (g_overlay && g_overlay.superview == win) return;
    UIView *parent = win.rootViewController.view ?: win;
    g_overlay = [[OpenFaythTouchOverlay alloc] initWithFrame:parent.bounds];
    [parent addSubview:g_overlay];
    [parent bringSubviewToFront:g_overlay];
}

/* Always read true physical pixels from UIWindow bounds * nativeScale,
 * never from CAMetalLayer.drawableSize (which wgpu initially configures to 512x416). */
void openfayth_ios_drawable_size(int *out_w, int *out_h) {
    UIWindow *win = find_active_sdl_window();
    if (!win) {
        if (out_w) *out_w = 0;
        if (out_h) *out_h = 0;
        return;
    }
    CGFloat scale = win.screen ? win.screen.nativeScale : [UIScreen mainScreen].nativeScale;
    CGSize sz = win.bounds.size;
    if (out_w) *out_w = (int)lrint(sz.width * scale);
    if (out_h) *out_h = (int)lrint(sz.height * scale);
}

void openfayth_ios_set_gamepad_connected(int connected) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (g_overlay) {
            g_overlay.gamepadConnected = (connected != 0);
            [g_overlay refreshVisibility];
        }
    });
}

uint16_t openfayth_ios_touch_buttons(void) {
    return atomic_load_explicit(&g_touch_buttons, memory_order_relaxed);
}

int openfayth_ios_touch_stick(uint8_t *lx, uint8_t *ly) {
    int active = atomic_load_explicit(&g_touch_stick_active, memory_order_relaxed);
    if (lx) *lx = atomic_load_explicit(&g_touch_stick_x, memory_order_relaxed);
    if (ly) *ly = atomic_load_explicit(&g_touch_stick_y, memory_order_relaxed);
    return active;
}

int openfayth_ios_consume_menu_request(void) {
    return atomic_exchange_explicit(&g_menu_requested, 0, memory_order_relaxed);
}

void openfayth_ios_show_missing_iso_alert(const char *docs_dir) {
    NSString *path = docs_dir ? [NSString stringWithUTF8String:docs_dir] : @"Documents";
    dispatch_async(dispatch_get_main_queue(), ^{
        UIWindow *win = find_active_sdl_window();
        UIViewController *vc = win.rootViewController;
        if (!vc) return;
        NSString *msg = [NSString stringWithFormat:
            @"Copy your own PAL Final Fantasy X disc image as game.iso into the OpenFayth folder in the Files app, then relaunch.\n\nFolder:\n%@",
            path];
        UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"OpenFayth — Disc image missing"
                                                                       message:msg
                                                                preferredStyle:UIAlertControllerStyleAlert];
        [alert addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:nil]];
        [vc presentViewController:alert animated:YES completion:nil];
    });
}

int main(int argc, char *argv[]) {
    @autoreleasepool {
        AVAudioSession *session = [AVAudioSession sharedInstance];
        [session setCategory:AVAudioSessionCategoryPlayback error:nil];
        [session setPreferredSampleRate:48000.0 error:nil];
        [session setPreferredIOBufferDuration:0.010 error:nil];
        [session setActive:YES error:nil];
        setenv("SDL_ACCELEROMETER_AS_JOYSTICK", "0", 1);
        setenv("SDL_IOS_ORIENTATIONS", "LandscapeLeft LandscapeRight", 1);
        return SDL_UIKitRunApp(argc, argv, SDL_main);
    }
}
