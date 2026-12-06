// MeshDesk Native macOS UI — Authentic AppKit Liquid Glass Tray, HUD & Mini Control Center.
// Compiles cleanly on macOS 13–26 SDKs (uses runtime NSGlassEffectView lookup on macOS 26+
// with automatic NSVisualEffectView Popover fallback on macOS 13–15). Zero WebKit dependency.

#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/message.h>

typedef void (*MeshActionCallback)(const char *action_json);

static const CGFloat kHudWidth = 312.0;
static const CGFloat kHudHeight = 48.0;
static const CGFloat kHudRadius = 24.0;

static const CGFloat kMiniWidth = 356.0;
static const CGFloat kMiniHeight = 532.0;
static const CGFloat kMiniRadius = 18.0;

static MeshActionCallback gActionCallback = NULL;

static void mesh_emit_action(NSDictionary *dict) {
    if (!gActionCallback || !dict) return;
    NSError *err = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:dict options:0 error:&err];
    if (!data || err) return;
    NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    if (json) {
        gActionCallback([json UTF8String]);
    }
}

static BOOL mesh_is_dark_appearance(NSAppearance *appearance) {
    if (!appearance) appearance = NSApp.effectiveAppearance;
    NSAppearanceName best = [appearance bestMatchFromAppearancesWithNames:@[
        NSAppearanceNameAqua,
        NSAppearanceNameDarkAqua
    ]];
    return [best isEqualToString:NSAppearanceNameDarkAqua];
}

static NSColor *mesh_dynamic_color(NSColor *light, NSColor *dark) {
    return [NSColor colorWithName:nil dynamicProvider:^NSColor *(NSAppearance *appearance) {
        return mesh_is_dark_appearance(appearance) ? dark : light;
    }];
}

static NSImage *mesh_symbol(NSString *name, CGFloat ptSize, NSFontWeight weight, NSColor *tint) {
    // Cache untinted template symbols to avoid repeated CoreSVG parsing.
    static NSMutableDictionary<NSString *, NSImage *> *baseCache = nil;
    if (!baseCache) {
        baseCache = [NSMutableDictionary dictionary];
    }
    NSString *key = [NSString stringWithFormat:@"%@|%.1f|%.2f", name ?: @"", ptSize, weight];
    NSImage *img = baseCache[key];
    if (!img) {
        img = [NSImage imageWithSystemSymbolName:name accessibilityDescription:nil];
        if (!img) return nil;
        NSImageSymbolConfiguration *cfg = [NSImageSymbolConfiguration configurationWithPointSize:ptSize weight:weight];
        img = [img imageWithSymbolConfiguration:cfg] ?: img;
        baseCache[key] = img;
    }
    if (tint) {
        NSImageSymbolConfiguration *colorCfg = [NSImageSymbolConfiguration configurationWithHierarchicalColor:tint];
        return [img imageWithSymbolConfiguration:colorCfg] ?: img;
    }
    return img;
}

static NSString *mesh_os_symbol_name(NSString *osKind) {
    if ([osKind isEqualToString:@"windows"]) return @"desktopcomputer";
    if ([osKind isEqualToString:@"linux"]) return @"server.rack";
    return @"apple.logo";
}

static NSString *mesh_os_label(NSString *osKind) {
    if ([osKind isEqualToString:@"windows"]) return @"Windows";
    if ([osKind isEqualToString:@"linux"]) return @"Linux";
    return @"macOS";
}

// Create native macOS 26 NSGlassEffectView (Regular) or fallback to NSVisualEffectView Popover,
// wrapped in a continuous-corner masked root NSView so borderless NSPanel never shows
// rectangular backing or shadow corner artifacts on macOS 26 Tahoe.
static NSView *mesh_create_glass_container(NSRect frame, CGFloat radius, NSView **outContainer) {
    NSRect bounds = NSMakeRect(0, 0, frame.size.width, frame.size.height);
    NSView *wrapper = [[NSView alloc] initWithFrame:bounds];
    wrapper.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    wrapper.wantsLayer = YES;
    wrapper.layer.opaque = NO;
    wrapper.layer.cornerRadius = radius;
    wrapper.layer.cornerCurve = kCACornerCurveContinuous;
    wrapper.layer.masksToBounds = YES;
    wrapper.layer.backgroundColor = NSColor.clearColor.CGColor;

    NSView *container = [[NSView alloc] initWithFrame:bounds];
    container.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    container.wantsLayer = YES;
    container.layer.opaque = NO;
    container.layer.cornerRadius = radius;
    container.layer.cornerCurve = kCACornerCurveContinuous;
    container.layer.masksToBounds = YES;

    Class glassCls = NSClassFromString(@"NSGlassEffectView");
    if (glassCls != Nil) {
        NSView *glass = [[glassCls alloc] initWithFrame:bounds];
        glass.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        SEL setStyleSel = NSSelectorFromString(@"setStyle:");
        if ([glass respondsToSelector:setStyleSel]) {
            ((void (*)(id, SEL, NSInteger))objc_msgSend)(glass, setStyleSel, 0); // Regular
        }
        SEL setRadiusSel = NSSelectorFromString(@"setCornerRadius:");
        if ([glass respondsToSelector:setRadiusSel]) {
            ((void (*)(id, SEL, CGFloat))objc_msgSend)(glass, setRadiusSel, radius);
        }
        SEL setClipsSel = NSSelectorFromString(@"setClipsToBounds:");
        if ([glass respondsToSelector:setClipsSel]) {
            ((void (*)(id, SEL, BOOL))objc_msgSend)(glass, setClipsSel, YES);
        }
        SEL setContentSel = NSSelectorFromString(@"setContentView:");
        if ([glass respondsToSelector:setContentSel]) {
            ((void (*)(id, SEL, id))objc_msgSend)(glass, setContentSel, container);
        } else {
            [glass addSubview:container];
        }
        [wrapper addSubview:glass];
        if (outContainer) *outContainer = container;
        return wrapper;
    }

    NSVisualEffectView *vev = [[NSVisualEffectView alloc] initWithFrame:bounds];
    vev.material = NSVisualEffectMaterialPopover;
    vev.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    vev.state = NSVisualEffectStateActive;
    vev.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    vev.wantsLayer = YES;
    vev.layer.cornerRadius = radius;
    vev.layer.cornerCurve = kCACornerCurveContinuous;
    vev.layer.masksToBounds = YES;
    [vev addSubview:container];
    [wrapper addSubview:vev];
    if (outContainer) *outContainer = container;
    return wrapper;
}

// ---------------------------------------------------------------------------
// Reusable appearance-reactive views
// ---------------------------------------------------------------------------

@interface MeshFlippedView : NSView
@end

@implementation MeshFlippedView
- (BOOL)isFlipped { return YES; }
@end

@interface MeshBoxView : NSView
@property (nonatomic, strong) NSColor *fillColor;
@property (nonatomic, strong) NSColor *strokeColor;
@property (nonatomic, assign) CGFloat cornerRadius;
@property (nonatomic, assign) CGFloat strokeWidth;
@property (nonatomic, assign) BOOL flippedCoords;
@end

@implementation MeshBoxView
- (instancetype)initWithFrame:(NSRect)frameRect {
    if ((self = [super initWithFrame:frameRect])) {
        self.wantsLayer = YES;
        _strokeWidth = 1.0;
        _flippedCoords = YES;
    }
    return self;
}
- (BOOL)isFlipped { return _flippedCoords; }
- (BOOL)wantsUpdateLayer { return YES; }
- (void)updateLayer {
    [self.effectiveAppearance performAsCurrentDrawingAppearance:^{
        self.layer.backgroundColor = self.fillColor ? self.fillColor.CGColor : NSColor.clearColor.CGColor;
        self.layer.borderColor = self.strokeColor ? self.strokeColor.CGColor : NSColor.clearColor.CGColor;
        self.layer.borderWidth = self.strokeColor ? self.strokeWidth : 0.0;
        self.layer.cornerRadius = self.cornerRadius;
        self.layer.cornerCurve = kCACornerCurveContinuous;
        self.layer.masksToBounds = YES;
    }];
}
- (void)setFillColor:(NSColor *)fillColor {
    _fillColor = fillColor;
    self.needsDisplay = YES;
}
- (void)setStrokeColor:(NSColor *)strokeColor {
    _strokeColor = strokeColor;
    self.needsDisplay = YES;
}
- (void)setCornerRadius:(CGFloat)cornerRadius {
    _cornerRadius = cornerRadius;
    self.needsDisplay = YES;
}
- (void)setStrokeWidth:(CGFloat)strokeWidth {
    _strokeWidth = strokeWidth;
    self.needsDisplay = YES;
}
@end

static NSTextField *mesh_label(NSString *text, CGFloat size, NSFontWeight weight, NSColor *color, BOOL mono) {
    NSTextField *tf = [NSTextField labelWithString:text ?: @""];
    tf.font = mono
        ? [NSFont monospacedSystemFontOfSize:size weight:weight]
        : [NSFont systemFontOfSize:size weight:weight];
    tf.textColor = color ?: NSColor.labelColor;
    tf.lineBreakMode = NSLineBreakByTruncatingTail;
    tf.maximumNumberOfLines = 1;
    tf.selectable = NO;
    return tf;
}

@interface MeshActionButton : NSButton
@property (nonatomic, copy) void (^onTap)(void);
@property (nonatomic, strong) NSColor *normalBg;
@property (nonatomic, strong) NSColor *hoverBg;
@property (nonatomic, strong) NSColor *borderCol;
@property (nonatomic, assign) CGFloat btnRadius;
@property (nonatomic, assign) BOOL hovered;
@end

@implementation MeshActionButton {
    NSTrackingArea *_tracking;
}
- (instancetype)initWithFrame:(NSRect)frameRect {
    if ((self = [super initWithFrame:frameRect])) {
        self.bordered = NO;
        self.bezelStyle = NSBezelStyleInline;
        self.wantsLayer = YES;
        self.focusRingType = NSFocusRingTypeNone;
        self.target = self;
        self.action = @selector(handleTap:);
        _btnRadius = 7.0;
    }
    return self;
}
- (void)handleTap:(id)sender {
    if (self.onTap) self.onTap();
}
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_tracking) [self removeTrackingArea:_tracking];
    _tracking = [[NSTrackingArea alloc] initWithRect:self.bounds
                                             options:(NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect)
                                               owner:self
                                            userInfo:nil];
    [self addTrackingArea:_tracking];
}
- (void)mouseEntered:(NSEvent *)event {
    _hovered = YES;
    self.needsDisplay = YES;
}
- (void)mouseExited:(NSEvent *)event {
    _hovered = NO;
    self.needsDisplay = YES;
}
- (BOOL)wantsUpdateLayer { return YES; }
- (void)updateLayer {
    [self.effectiveAppearance performAsCurrentDrawingAppearance:^{
        NSColor *bg = (self.hovered && self.hoverBg) ? self.hoverBg : self.normalBg;
        self.layer.backgroundColor = bg ? bg.CGColor : NSColor.clearColor.CGColor;
        self.layer.borderColor = self.borderCol ? self.borderCol.CGColor : NSColor.clearColor.CGColor;
        self.layer.borderWidth = self.borderCol ? 1.0 : 0.0;
        self.layer.cornerRadius = self.btnRadius;
        self.layer.cornerCurve = kCACornerCurveContinuous;
    }];
}
@end

// ---------------------------------------------------------------------------
// Native Device Row with Click Focus + File Drag-and-Drop (NSDraggingDestination)
// ---------------------------------------------------------------------------

@interface MeshDeviceRowView : MeshBoxView <NSDraggingDestination>
@property (nonatomic, copy) NSString *nodeId;
@property (nonatomic, copy) NSString *nodeName;
@property (nonatomic, assign) BOOL online;
@property (nonatomic, assign) BOOL isLocal;
@property (nonatomic, assign) BOOL isFocused;
@property (nonatomic, assign) BOOL kvmEnabled;
@property (nonatomic, assign) BOOL dropHover;
@property (nonatomic, assign) BOOL mouseHover;
@property (nonatomic, strong) NSTextField *dropBadge;
@property (nonatomic, strong) NSButton *termBtn;
@end

@implementation MeshDeviceRowView {
    NSTrackingArea *_tracking;
}
- (instancetype)initWithFrame:(NSRect)frameRect {
    if ((self = [super initWithFrame:frameRect])) {
        self.cornerRadius = 9.0;
        [self registerForDraggedTypes:@[NSPasteboardTypeFileURL]];
    }
    return self;
}
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_tracking) [self removeTrackingArea:_tracking];
    _tracking = [[NSTrackingArea alloc] initWithRect:self.bounds
                                             options:(NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect)
                                               owner:self
                                            userInfo:nil];
    [self addTrackingArea:_tracking];
}
- (void)refreshAppearance {
    if (self.dropHover) {
        self.fillColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.22],
            [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.28]
        );
        self.strokeColor = [NSColor systemBlueColor];
        self.strokeWidth = 1.5;
    } else if (self.isFocused && self.kvmEnabled) {
        self.fillColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.16],
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.20]
        );
        self.strokeColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.02 green:0.59 blue:0.41 alpha:0.38],
            [NSColor colorWithSRGBRed:0.20 green:0.83 blue:0.60 alpha:0.42]
        );
        self.strokeWidth = 1.0;
    } else if (self.isFocused) {
        self.fillColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.14],
            [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.22]
        );
        self.strokeColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.15 green:0.39 blue:0.92 alpha:0.34],
            [NSColor colorWithSRGBRed:0.38 green:0.65 blue:0.98 alpha:0.40]
        );
        self.strokeWidth = 1.0;
    } else if (self.mouseHover && self.online) {
        self.fillColor = mesh_dynamic_color(
            [NSColor colorWithWhite:1.0 alpha:0.44],
            [NSColor colorWithWhite:1.0 alpha:0.11]
        );
        self.strokeColor = mesh_dynamic_color(
            [NSColor colorWithWhite:0.0 alpha:0.14],
            [NSColor colorWithWhite:1.0 alpha:0.18]
        );
        self.strokeWidth = 1.0;
    } else {
        self.fillColor = mesh_dynamic_color(
            [NSColor colorWithWhite:1.0 alpha:0.24],
            [NSColor colorWithWhite:0.0 alpha:0.18]
        );
        self.strokeColor = mesh_dynamic_color(
            [NSColor colorWithWhite:0.0 alpha:0.08],
            [NSColor colorWithWhite:1.0 alpha:0.10]
        );
        self.strokeWidth = 1.0;
    }
    self.dropBadge.hidden = !self.dropHover;
    self.termBtn.hidden = self.dropHover || !self.online;
    self.alphaValue = self.online ? 1.0 : 0.56;
}
- (void)mouseEntered:(NSEvent *)event {
    self.mouseHover = YES;
    [self refreshAppearance];
}
- (void)mouseExited:(NSEvent *)event {
    self.mouseHover = NO;
    [self refreshAppearance];
}
- (BOOL)mouseDownCanMoveWindow { return NO; }
- (void)mouseDown:(NSEvent *)event {
    // Claim mouseDown so movableByWindowBackground does not swallow device clicks.
}
- (void)mouseUp:(NSEvent *)event {
    if (!self.online) return;
    NSPoint loc = [self convertPoint:event.locationInWindow fromView:nil];
    if (NSPointInRect(loc, self.bounds) && (!self.termBtn || self.termBtn.hidden || !NSPointInRect(loc, self.termBtn.frame))) {
        mesh_emit_action(@{ @"action": @"focus_node", @"nodeId": self.nodeId ?: @"" });
    }
}
- (BOOL)canAcceptFileDrop {
    return self.online && !self.isLocal;
}
static BOOL gMiniDragActive = NO;

- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    if (![self canAcceptFileDrop]) return NSDragOperationNone;
    gMiniDragActive = YES;
    self.dropHover = YES;
    [self refreshAppearance];
    return NSDragOperationCopy;
}
- (NSDragOperation)draggingUpdated:(id<NSDraggingInfo>)sender {
    return [self canAcceptFileDrop] ? NSDragOperationCopy : NSDragOperationNone;
}
- (void)draggingExited:(id<NSDraggingInfo>)sender {
    gMiniDragActive = NO;
    self.dropHover = NO;
    [self refreshAppearance];
}
- (void)draggingEnded:(id<NSDraggingInfo>)sender {
    gMiniDragActive = NO;
    self.dropHover = NO;
    [self refreshAppearance];
}
- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    gMiniDragActive = NO;
    self.dropHover = NO;
    [self refreshAppearance];
    if (![self canAcceptFileDrop]) return NO;

    NSPasteboard *pb = [sender draggingPasteboard];
    NSArray<NSURL *> *urls = [pb readObjectsForClasses:@[[NSURL class]]
                                               options:@{ NSPasteboardURLReadingFileURLsOnlyKey: @YES }];
    if (urls.count == 0) return NO;
    NSMutableArray<NSString *> *paths = [NSMutableArray arrayWithCapacity:urls.count];
    for (NSURL *url in urls) {
        if (url.path.length > 0) [paths addObject:url.path];
    }
    if (paths.count == 0) return NO;
    mesh_emit_action(@{
        @"action": @"send_files",
        @"nodeId": self.nodeId ?: @"",
        @"nodeName": self.nodeName ?: @"",
        @"paths": paths
    });
    return YES;
}
@end

// ---------------------------------------------------------------------------
// Native Liquid Glass HUD Panel (0ms white flash, <1MB RAM, genuine Liquid Glass)
// ---------------------------------------------------------------------------

@interface MeshHudPanel : NSPanel
@end

@implementation MeshHudPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

// ---------------------------------------------------------------------------
// Native Liquid Glass Mini Control Center Panel
// ---------------------------------------------------------------------------

@interface MeshMiniPanel : NSPanel
@property (nonatomic, copy) void (^onEscape)(void);
@property (nonatomic, copy) void (^onDigitSlot)(NSInteger slot);
@end

@implementation MeshMiniPanel
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return NO; }
- (void)keyDown:(NSEvent *)event {
    if (event.keyCode == 53) { // Escape
        if (self.onEscape) self.onEscape();
        return;
    }
    NSUInteger mods = event.modifierFlags & NSEventModifierFlagDeviceIndependentFlagsMask;
    if (mods == 0 && event.charactersIgnoringModifiers.length == 1) {
        unichar ch = [event.charactersIgnoringModifiers characterAtIndex:0];
        if (ch >= '1' && ch <= '9') {
            if (self.onDigitSlot) self.onDigitSlot((NSInteger)(ch - '0'));
            return;
        }
    }
    [super keyDown:event];
}
@end

// ---------------------------------------------------------------------------
// Main Native Controller (NSStatusItem + NSMenu + HUD + Mini Panel)
// ---------------------------------------------------------------------------

@interface MeshNativeController : NSObject <NSWindowDelegate>
@property (nonatomic, strong) NSStatusItem *statusItem;
@property (nonatomic, strong) NSImage *trayActiveIcon;
@property (nonatomic, strong) NSImage *trayPausedIcon;
@property (nonatomic, strong) NSImage *appIcon;
@property (nonatomic, strong) NSMenu *trayMenu;

// HUD
@property (nonatomic, strong) MeshHudPanel *hudPanel;
@property (nonatomic, strong) MeshBoxView *hudIconBadge;
@property (nonatomic, strong) NSImageView *hudIconView;
@property (nonatomic, strong) NSImageView *hudArrowView;
@property (nonatomic, strong) NSTextField *hudNameLabel;
@property (nonatomic, strong) MeshBoxView *hudTagBox;
@property (nonatomic, strong) NSTextField *hudTagLabel;
@property (nonatomic, strong) MeshBoxView *hudSlotBox;
@property (nonatomic, strong) NSTextField *hudSlotLabel;
@property (nonatomic, strong) NSTimer *hudHideTimer;
@property (nonatomic, assign) uint64_t hudSeq;

// Mini Panel
@property (nonatomic, strong) MeshMiniPanel *miniPanel;
@property (nonatomic, strong) MeshFlippedView *miniContent;
@property (nonatomic, strong) NSTextField *miniRamLabel;
@property (nonatomic, strong) MeshActionButton *miniAutostartBtn;
@property (nonatomic, strong) MeshActionButton *miniPinBtn;

@property (nonatomic, strong) MeshBoxView *miniHeroCard;
@property (nonatomic, strong) MeshBoxView *miniHeroIconBox;
@property (nonatomic, strong) NSImageView *miniHeroIconView;
@property (nonatomic, strong) NSTextField *miniOnlineLabel;
@property (nonatomic, strong) NSTextField *miniFocusedNameLabel;
@property (nonatomic, strong) MeshBoxView *miniFocusedSlotBox;
@property (nonatomic, strong) NSTextField *miniFocusedSlotLabel;
@property (nonatomic, strong) NSSwitch *miniKvmSwitch;

@property (nonatomic, strong) NSScrollView *miniDevicesScroll;
@property (nonatomic, strong) MeshFlippedView *miniDevicesDoc;

@property (nonatomic, strong) NSSegmentedControl *miniClipSeg;
@property (nonatomic, strong) MeshBoxView *miniClipDot;
@property (nonatomic, strong) NSTextField *miniClipStatusLabel;
@property (nonatomic, strong) NSTextField *miniClipTextLabel;
@property (nonatomic, strong) NSTextField *miniClipOriginLabel;
@property (nonatomic, strong) MeshActionButton *miniClipActionBtn;

@property (nonatomic, strong) MeshActionButton *miniVersionBtn;

// Toast inside Mini
@property (nonatomic, strong) MeshBoxView *miniToastBox;
@property (nonatomic, strong) NSTextField *miniToastLabel;
@property (nonatomic, strong) NSTimer *miniToastTimer;

@property (nonatomic, strong) NSDictionary *latestState;
@property (nonatomic, assign) BOOL miniPinned;
@property (nonatomic, assign) NSTimeInterval miniOpenedAt;
@property (nonatomic, copy) NSString *latestClipText;
@property (nonatomic, copy) NSString *latestClipKind;
@property (nonatomic, copy) NSString *lastMenuSignature;
@end

static MeshNativeController *gController = nil;

@implementation MeshNativeController

- (instancetype)initWithTrayActive:(NSData *)activeData
                        trayPaused:(NSData *)pausedData
                           appIcon:(NSData *)appIconData {
    if ((self = [super init])) {
        _trayActiveIcon = [self loadTemplateIcon:activeData];
        _trayPausedIcon = [self loadTemplateIcon:pausedData];
        if (appIconData.length > 0) {
            _appIcon = [[NSImage alloc] initWithData:appIconData];
        }
        [self setupStatusItem];
        [self buildHudPanel];
        [self buildMiniPanel];
    }
    return self;
}

- (NSImage *)loadTemplateIcon:(NSData *)data {
    if (data.length == 0) return nil;
    NSImage *img = [[NSImage alloc] initWithData:data];
    img.size = NSMakeSize(18, 18);
    img.template = YES;
    return img;
}

- (void)setupStatusItem {
    self.statusItem = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
    NSStatusBarButton *btn = self.statusItem.button;
    if (btn) {
        btn.image = self.trayActiveIcon;
        btn.toolTip = @"MeshDesk · 轻量后台运行中";
        [btn sendActionOn:(NSEventMaskLeftMouseUp | NSEventMaskRightMouseUp)];
        btn.target = self;
        btn.action = @selector(onStatusItemClicked:);
    }
}

- (void)onStatusItemClicked:(id)sender {
    NSEvent *ev = [NSApp currentEvent];
    BOOL isRight = (ev.type == NSEventTypeRightMouseUp) ||
                   ((ev.modifierFlags & NSEventModifierFlagControl) != 0);
    if (isRight) {
        [self hideMiniPanel];
        NSStatusBarButton *btn = self.statusItem.button;
        if (self.trayMenu && btn) {
            [self.trayMenu popUpMenuPositioningItem:nil
                                         atLocation:NSMakePoint(0, NSHeight(btn.bounds) + 4.0)
                                             inView:btn];
        }
    } else {
        [self toggleMiniPanel];
    }
}

// ---------------------------------------------------------------------------
// Native Tray NSMenu
// ---------------------------------------------------------------------------

- (void)rebuildTrayMenuFromState:(NSDictionary *)st {
    NSString *sig = st[@"menuSignature"] ?: @"";
    if ([sig isEqualToString:self.lastMenuSignature] && self.trayMenu != nil) {
        return;
    }
    self.lastMenuSignature = sig;

    BOOL kvmEnabled = [st[@"kvmEnabled"] boolValue];
    NSArray *nodes = st[@"nodes"] ?: @[];
    NSString *focusedName = st[@"focusedName"] ?: @"未聚焦";
    NSString *localClip = st[@"localClipMode"] ?: @"bidirectional";
    BOOL showHud = [st[@"showSwitchHud"] boolValue];
    BOOL autostart = [st[@"autostartEnabled"] boolValue];
    BOOL closeLight = [st[@"closeToLightweight"] boolValue];
    NSString *version = st[@"version"] ?: @"0.1.14";
    NSInteger onlineCount = [st[@"onlineCount"] integerValue];

    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"MeshDesk"];
    menu.autoenablesItems = NO;

    NSString *headerTitle = [NSString stringWithFormat:@"MeshDesk · %@ · %@ (%ld/%lu 在线)",
                             kvmEnabled ? @"KVM 运行中" : @"KVM 已暂停",
                             focusedName,
                             (long)onlineCount,
                             (unsigned long)nodes.count];
    NSMenuItem *header = [[NSMenuItem alloc] initWithTitle:headerTitle action:nil keyEquivalent:@""];
    header.enabled = NO;
    header.image = mesh_symbol(@"circle.fill", 9, NSFontWeightRegular, kvmEnabled ? NSColor.systemGreenColor : NSColor.tertiaryLabelColor);
    [menu addItem:header];
    [menu addItem:[NSMenuItem separatorItem]];

    // Devices submenu
    NSMenu *devSub = [[NSMenu alloc] initWithTitle:@"切换焦点设备"];
    devSub.autoenablesItems = NO;
    for (NSDictionary *n in nodes) {
        NSString *nid = n[@"nodeId"] ?: @"";
        NSString *name = n[@"name"] ?: @"Node";
        BOOL online = [n[@"online"] boolValue];
        BOOL isLocal = [n[@"isLocal"] boolValue];
        BOOL isFocused = [n[@"focused"] boolValue];
        NSNumber *slot = [n[@"slot"] isKindOfClass:[NSNumber class]] ? n[@"slot"] : nil;
        NSString *slotStr = slot ? [NSString stringWithFormat:@"  ⌥%@", slot] : @"";
        NSString *suffix = isLocal ? @" (本机)" : (online ? @"" : @" (离线)");
        NSString *title = [NSString stringWithFormat:@"%@%@%@", name, suffix, slotStr];
        NSMenuItem *it = [[NSMenuItem alloc] initWithTitle:title
                                                    action:@selector(onMenuAction:)
                                             keyEquivalent:@""];
        it.target = self;
        it.enabled = online;
        it.state = isFocused ? NSControlStateValueOn : NSControlStateValueOff;
        it.representedObject = @{ @"action": @"focus_node", @"nodeId": nid };
        it.image = mesh_symbol(mesh_os_symbol_name(n[@"os"]), 12, NSFontWeightMedium, nil);
        [devSub addItem:it];
    }
    NSMenuItem *devItem = [[NSMenuItem alloc] initWithTitle:@"切换焦点设备" action:nil keyEquivalent:@""];
    devItem.submenu = devSub;
    devItem.image = mesh_symbol(@"display.2", 13, NSFontWeightMedium, nil);
    [menu addItem:devItem];

    NSMenuItem *kvmItem = [[NSMenuItem alloc] initWithTitle:kvmEnabled ? @"暂停 KVM 键鼠共享" : @"开启 KVM 键鼠共享"
                                                     action:@selector(onMenuAction:)
                                              keyEquivalent:@""];
    kvmItem.target = self;
    kvmItem.representedObject = @{ @"action": @"toggle_kvm", @"enabled": @(!kvmEnabled) };
    kvmItem.image = mesh_symbol(kvmEnabled ? @"pause.circle" : @"play.circle", 13, NSFontWeightMedium, nil);
    [menu addItem:kvmItem];

    // Clipboard submenu
    NSMenu *clipSub = [[NSMenu alloc] initWithTitle:@"剪贴板同步"];
    NSArray *modes = @[
        @[@"bidirectional", @"双向自动同步"],
        @[@"send_only", @"仅发送本机复制"],
        @[@"paused", @"暂停剪贴板同步"]
    ];
    for (NSArray *pair in modes) {
        NSMenuItem *ci = [[NSMenuItem alloc] initWithTitle:pair[1] action:@selector(onMenuAction:) keyEquivalent:@""];
        ci.target = self;
        ci.state = [localClip isEqualToString:pair[0]] ? NSControlStateValueOn : NSControlStateValueOff;
        ci.representedObject = @{ @"action": @"set_clipboard_mode", @"mode": pair[0] };
        [clipSub addItem:ci];
    }
    NSMenuItem *clipItem = [[NSMenuItem alloc] initWithTitle:@"剪贴板同步" action:nil keyEquivalent:@""];
    clipItem.submenu = clipSub;
    clipItem.image = mesh_symbol(@"doc.on.clipboard", 13, NSFontWeightMedium, nil);
    [menu addItem:clipItem];

    NSMenuItem *panicItem = [[NSMenuItem alloc] initWithTitle:@"Panic 紧急释放"
                                                       action:@selector(onMenuAction:)
                                                keyEquivalent:@""];
    panicItem.target = self;
    panicItem.representedObject = @{ @"action": @"panic" };
    panicItem.image = mesh_symbol(@"exclamationmark.shield", 13, NSFontWeightMedium, nil);
    [menu addItem:panicItem];

    [menu addItem:[NSMenuItem separatorItem]];

    // Prefs submenu
    NSMenu *prefSub = [[NSMenu alloc] initWithTitle:@"偏好设置"];
    NSMenuItem *hudToggle = [[NSMenuItem alloc] initWithTitle:@"切屏浮动提示 (HUD)" action:@selector(onMenuAction:) keyEquivalent:@""];
    hudToggle.target = self;
    hudToggle.state = showHud ? NSControlStateValueOn : NSControlStateValueOff;
    hudToggle.representedObject = @{ @"action": @"set_pref", @"showSwitchHud": @(!showHud) };
    [prefSub addItem:hudToggle];

    NSMenuItem *autoToggle = [[NSMenuItem alloc] initWithTitle:@"开机静默自启" action:@selector(onMenuAction:) keyEquivalent:@""];
    autoToggle.target = self;
    autoToggle.state = autostart ? NSControlStateValueOn : NSControlStateValueOff;
    autoToggle.representedObject = @{ @"action": @"set_autostart", @"enabled": @(!autostart) };
    [prefSub addItem:autoToggle];

    NSMenuItem *closeToggle = [[NSMenuItem alloc] initWithTitle:@"关闭窗口转轻量模式" action:@selector(onMenuAction:) keyEquivalent:@""];
    closeToggle.target = self;
    closeToggle.state = closeLight ? NSControlStateValueOn : NSControlStateValueOff;
    closeToggle.representedObject = @{ @"action": @"set_pref", @"closeToLightweight": @(!closeLight) };
    [prefSub addItem:closeToggle];

    NSMenuItem *prefItem = [[NSMenuItem alloc] initWithTitle:@"偏好设置" action:nil keyEquivalent:@""];
    prefItem.submenu = prefSub;
    prefItem.image = mesh_symbol(@"gearshape", 13, NSFontWeightMedium, nil);
    [menu addItem:prefItem];

    NSMenuItem *folderItem = [[NSMenuItem alloc] initWithTitle:@"打开接收目录" action:@selector(onMenuAction:) keyEquivalent:@""];
    folderItem.target = self;
    folderItem.representedObject = @{ @"action": @"reveal_receive_dir" };
    folderItem.image = mesh_symbol(@"folder", 13, NSFontWeightMedium, nil);
    [menu addItem:folderItem];

    [menu addItem:[NSMenuItem separatorItem]];

    NSMenuItem *miniItem = [[NSMenuItem alloc] initWithTitle:@"轻量控制台" action:@selector(onToggleMiniMenu:) keyEquivalent:@""];
    miniItem.target = self;
    miniItem.image = mesh_symbol(@"menubar.dock.rectangle", 13, NSFontWeightMedium, nil);
    [menu addItem:miniItem];

    NSMenuItem *mainItem = [[NSMenuItem alloc] initWithTitle:@"完整控制面板" action:@selector(onMenuAction:) keyEquivalent:@""];
    mainItem.target = self;
    mainItem.representedObject = @{ @"action": @"open_main" };
    mainItem.image = mesh_symbol(@"macwindow", 13, NSFontWeightMedium, nil);
    [menu addItem:mainItem];

    NSMenuItem *updItem = [[NSMenuItem alloc] initWithTitle:[NSString stringWithFormat:@"检查更新 · v%@", version]
                                                     action:@selector(onMenuAction:)
                                              keyEquivalent:@""];
    updItem.target = self;
    updItem.representedObject = @{ @"action": @"open_main", @"openAction": @"updates" };
    updItem.image = mesh_symbol(@"arrow.down.circle", 13, NSFontWeightMedium, nil);
    [menu addItem:updItem];

    [menu addItem:[NSMenuItem separatorItem]];

    NSMenuItem *quitItem = [[NSMenuItem alloc] initWithTitle:@"退出 MeshDesk" action:@selector(onMenuAction:) keyEquivalent:@""];
    quitItem.target = self;
    quitItem.representedObject = @{ @"action": @"quit" };
    quitItem.image = mesh_symbol(@"power", 13, NSFontWeightMedium, nil);
    [menu addItem:quitItem];

    self.trayMenu = menu;
}

- (void)onMenuAction:(NSMenuItem *)sender {
    if ([sender.representedObject isKindOfClass:[NSDictionary class]]) {
        mesh_emit_action(sender.representedObject);
    }
}

- (void)onToggleMiniMenu:(id)sender {
    [self toggleMiniPanel];
}

// ---------------------------------------------------------------------------
// Native Liquid Glass HUD Capsule
// ---------------------------------------------------------------------------

- (void)buildHudPanel {
    NSRect frame = NSMakeRect(0, 0, kHudWidth, kHudHeight);
    MeshHudPanel *panel = [[MeshHudPanel alloc] initWithContentRect:frame
                                                          styleMask:(NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel)
                                                            backing:NSBackingStoreBuffered
                                                              defer:NO];
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    panel.ignoresMouseEvents = YES;
    panel.level = NSStatusWindowLevel;
    panel.hidesOnDeactivate = NO;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                               NSWindowCollectionBehaviorStationary |
                               NSWindowCollectionBehaviorFullScreenAuxiliary |
                               NSWindowCollectionBehaviorIgnoresCycle;
    panel.alphaValue = 0.0;

    NSView *container = nil;
    NSView *glass = mesh_create_glass_container(frame, kHudRadius, &container);
    panel.contentView = glass;

    MeshFlippedView *root = [[MeshFlippedView alloc] initWithFrame:NSMakeRect(0, 0, kHudWidth, kHudHeight)];
    root.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [container addSubview:root];

    // Left status icon badge (26x26)
    self.hudIconBadge = [[MeshBoxView alloc] initWithFrame:NSMakeRect(12, 11, 26, 26)];
    self.hudIconBadge.cornerRadius = 13.0;
    [root addSubview:self.hudIconBadge];

    self.hudIconView = [[NSImageView alloc] initWithFrame:NSMakeRect(5, 5, 16, 16)];
    self.hudIconView.imageScaling = NSImageScaleProportionallyDown;
    [self.hudIconBadge addSubview:self.hudIconView];

    // Arrow icon
    self.hudArrowView = [[NSImageView alloc] initWithFrame:NSMakeRect(45, 17, 13, 14)];
    self.hudArrowView.image = mesh_symbol(@"arrow.right", 11, NSFontWeightSemibold, NSColor.secondaryLabelColor);
    self.hudArrowView.imageScaling = NSImageScaleProportionallyDown;
    [root addSubview:self.hudArrowView];

    // Hostname label
    self.hudNameLabel = mesh_label(@"MeshDesk", 13.0, NSFontWeightSemibold, NSColor.labelColor, NO);
    self.hudNameLabel.frame = NSMakeRect(63, 15, 145, 18);
    [root addSubview:self.hudNameLabel];

    // Right tag pill ("本机" / "已暂停" / "Esc×3 回本机")
    self.hudTagBox = [[MeshBoxView alloc] initWithFrame:NSMakeRect(212, 14, 42, 20)];
    self.hudTagBox.cornerRadius = 6.0;
    self.hudTagBox.fillColor = mesh_dynamic_color(
        [NSColor colorWithWhite:0.0 alpha:0.07],
        [NSColor colorWithWhite:1.0 alpha:0.12]
    );
    self.hudTagBox.strokeColor = mesh_dynamic_color(
        [NSColor colorWithWhite:0.0 alpha:0.10],
        [NSColor colorWithWhite:1.0 alpha:0.15]
    );
    [root addSubview:self.hudTagBox];

    self.hudTagLabel = mesh_label(@"本机", 10.5, NSFontWeightMedium, NSColor.secondaryLabelColor, NO);
    self.hudTagLabel.alignment = NSTextAlignmentCenter;
    self.hudTagLabel.frame = NSMakeRect(4, 2, 34, 15);
    [self.hudTagBox addSubview:self.hudTagLabel];

    // Keycap badge ("⌥1")
    self.hudSlotBox = [[MeshBoxView alloc] initWithFrame:NSMakeRect(260, 14, 34, 20)];
    self.hudSlotBox.cornerRadius = 6.0;
    self.hudSlotBox.fillColor = mesh_dynamic_color(
        [NSColor colorWithWhite:1.0 alpha:0.46],
        [NSColor colorWithWhite:1.0 alpha:0.14]
    );
    self.hudSlotBox.strokeColor = mesh_dynamic_color(
        [NSColor colorWithWhite:0.0 alpha:0.14],
        [NSColor colorWithWhite:1.0 alpha:0.20]
    );
    [root addSubview:self.hudSlotBox];

    self.hudSlotLabel = mesh_label(@"⌥1", 11.0, NSFontWeightSemibold, NSColor.labelColor, YES);
    self.hudSlotLabel.alignment = NSTextAlignmentCenter;
    self.hudSlotLabel.frame = NSMakeRect(3, 2, 28, 15);
    [self.hudSlotBox addSubview:self.hudSlotLabel];

    self.hudPanel = panel;
}

- (void)showHudWithPayload:(NSDictionary *)payload {
    NSString *name = payload[@"name"] ?: @"MeshDesk";
    NSString *osKind = payload[@"os"] ?: @"mac_os";
    BOOL isLocal = [payload[@"isLocal"] boolValue];
    BOOL kvmEnabled = [payload[@"kvmEnabled"] boolValue];
    NSNumber *slot = [payload[@"slot"] isKindOfClass:[NSNumber class]] ? payload[@"slot"] : nil;

    // Update icon badge
    if (kvmEnabled) {
        self.hudIconBadge.fillColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.18],
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.24]
        );
        self.hudIconBadge.strokeColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.02 green:0.59 blue:0.41 alpha:0.36],
            [NSColor colorWithSRGBRed:0.20 green:0.83 blue:0.60 alpha:0.44]
        );
        NSColor *em = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.02 green:0.47 blue:0.34 alpha:1.0],
            [NSColor colorWithSRGBRed:0.43 green:0.91 blue:0.72 alpha:1.0]
        );
        self.hudIconView.image = mesh_symbol(mesh_os_symbol_name(osKind), 13, NSFontWeightSemibold, em);
    } else {
        self.hudIconBadge.fillColor = mesh_dynamic_color(
            [NSColor colorWithWhite:0.0 alpha:0.07],
            [NSColor colorWithWhite:1.0 alpha:0.10]
        );
        self.hudIconBadge.strokeColor = mesh_dynamic_color(
            [NSColor colorWithWhite:0.0 alpha:0.12],
            [NSColor colorWithWhite:1.0 alpha:0.16]
        );
        self.hudIconView.image = mesh_symbol(@"exclamationmark.shield.fill", 12, NSFontWeightSemibold, NSColor.secondaryLabelColor);
    }

    self.hudNameLabel.stringValue = name;

    // Dynamic right-side sizing so hostname never overlaps tag or slot
    CGFloat rightEdge = kHudWidth - 14.0;
    if (slot != nil) {
        NSString *slotText = [NSString stringWithFormat:@"⌥%@", slot];
        self.hudSlotLabel.stringValue = slotText;
        CGFloat slotW = 30.0;
        rightEdge -= slotW;
        self.hudSlotBox.frame = NSMakeRect(rightEdge, 14, slotW, 20);
        self.hudSlotLabel.frame = NSMakeRect(0, 2, slotW, 15);
        self.hudSlotBox.hidden = NO;
        rightEdge -= 6.0;
    } else {
        self.hudSlotBox.hidden = YES;
    }

    NSString *tagText = !kvmEnabled ? @"已暂停" : (isLocal ? @"本机" : @"Esc×3 回本机");
    self.hudTagLabel.stringValue = tagText;
    self.hudTagLabel.font = (!kvmEnabled || !isLocal)
        ? [NSFont monospacedSystemFontOfSize:9.5 weight:NSFontWeightMedium]
        : [NSFont systemFontOfSize:10.5 weight:NSFontWeightMedium];
    NSSize tagSize = [tagText sizeWithAttributes:@{ NSFontAttributeName: self.hudTagLabel.font }];
    CGFloat tagW = ceil(tagSize.width) + 12.0;
    rightEdge -= tagW;
    self.hudTagBox.frame = NSMakeRect(rightEdge, 14, tagW, 20);
    self.hudTagLabel.frame = NSMakeRect(0, 2.5, tagW, 15);
    self.hudTagBox.hidden = NO;

    CGFloat nameX = 63.0;
    CGFloat nameW = MAX(48.0, rightEdge - 8.0 - nameX);
    self.hudNameLabel.frame = NSMakeRect(nameX, 15, nameW, 18);

    // Position bottom-center of primary screen
    NSScreen *screen = [NSScreen screens].firstObject ?: [NSScreen mainScreen];
    if (screen) {
        NSRect f = screen.frame;
        CGFloat x = f.origin.x + (f.size.width - kHudWidth) / 2.0;
        CGFloat y = f.origin.y + 72.0;
        [self.hudPanel setFrameOrigin:NSMakePoint(round(x), round(y))];
    }

    [self.hudHideTimer invalidate];
    self.hudSeq += 1;
    uint64_t expectedSeq = self.hudSeq;

    [self.hudPanel orderFrontRegardless];
    [self.hudPanel invalidateShadow];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *ctx) {
        ctx.duration = 0.14;
        self.hudPanel.animator.alphaValue = 1.0;
    } completionHandler:nil];

    __weak typeof(self) weakSelf = self;
    self.hudHideTimer = [NSTimer scheduledTimerWithTimeInterval:1.55 repeats:NO block:^(NSTimer * _Nonnull timer) {
        __strong typeof(weakSelf) strongSelf = weakSelf;
        if (!strongSelf || strongSelf.hudSeq != expectedSeq) return;
        [NSAnimationContext runAnimationGroup:^(NSAnimationContext *ctx) {
            ctx.duration = 0.22;
            strongSelf.hudPanel.animator.alphaValue = 0.0;
        } completionHandler:^{
            if (strongSelf.hudSeq == expectedSeq) {
                [strongSelf.hudPanel orderOut:nil];
            }
        }];
    }];
}

// ---------------------------------------------------------------------------
// Native Liquid Glass Mini Control Center Panel
// ---------------------------------------------------------------------------

- (void)buildMiniPanel {
    NSRect frame = NSMakeRect(0, 0, kMiniWidth, kMiniHeight);
    MeshMiniPanel *panel = [[MeshMiniPanel alloc] initWithContentRect:frame
                                                            styleMask:(NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel)
                                                              backing:NSBackingStoreBuffered
                                                                defer:NO];
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    panel.level = NSFloatingWindowLevel;
    panel.movableByWindowBackground = YES;
    panel.hidesOnDeactivate = NO;
    panel.delegate = self;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                               NSWindowCollectionBehaviorTransient |
                               NSWindowCollectionBehaviorFullScreenAuxiliary;

    __weak typeof(self) weakSelf = self;
    panel.onEscape = ^{ [weakSelf hideMiniPanel]; };
    panel.onDigitSlot = ^(NSInteger slot) {
        mesh_emit_action(@{ @"action": @"focus_slot", @"slot": @(slot) });
    };

    NSView *container = nil;
    NSView *glass = mesh_create_glass_container(frame, kMiniRadius, &container);
    panel.contentView = glass;

    MeshFlippedView *root = [[MeshFlippedView alloc] initWithFrame:NSMakeRect(0, 0, kMiniWidth, kMiniHeight)];
    root.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [container addSubview:root];
    self.miniContent = root;

    NSColor *cardFill = mesh_dynamic_color(
        [NSColor colorWithWhite:1.0 alpha:0.32],
        [NSColor colorWithWhite:1.0 alpha:0.075]
    );
    NSColor *cardStroke = mesh_dynamic_color(
        [NSColor colorWithWhite:0.0 alpha:0.09],
        [NSColor colorWithWhite:1.0 alpha:0.12]
    );
    NSColor *hairlineColor = mesh_dynamic_color(
        [NSColor colorWithWhite:0.0 alpha:0.09],
        [NSColor colorWithWhite:1.0 alpha:0.10]
    );
    NSColor *btnNormal = mesh_dynamic_color(
        [NSColor colorWithWhite:1.0 alpha:0.36],
        [NSColor colorWithWhite:1.0 alpha:0.09]
    );
    NSColor *btnHover = mesh_dynamic_color(
        [NSColor colorWithWhite:1.0 alpha:0.62],
        [NSColor colorWithWhite:1.0 alpha:0.16]
    );
    NSColor *btnBorder = mesh_dynamic_color(
        [NSColor colorWithWhite:0.0 alpha:0.11],
        [NSColor colorWithWhite:1.0 alpha:0.14]
    );
    NSColor *emeraldText = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.02 green:0.47 blue:0.34 alpha:1.0],
        [NSColor colorWithSRGBRed:0.43 green:0.91 blue:0.72 alpha:1.0]
    );

    // ---- 1. Header (0..44) ----
    if (self.appIcon) {
        NSImageView *logo = [[NSImageView alloc] initWithFrame:NSMakeRect(12, 11, 22, 22)];
        logo.image = self.appIcon;
        logo.imageScaling = NSImageScaleProportionallyUpOrDown;
        logo.wantsLayer = YES;
        logo.layer.cornerRadius = 5.0;
        logo.layer.masksToBounds = YES;
        [root addSubview:logo];
    }

    NSTextField *brand = mesh_label(@"MeshDesk", 13.0, NSFontWeightSemibold, NSColor.labelColor, NO);
    brand.frame = NSMakeRect(40, 13, 74, 18);
    [root addSubview:brand];

    MeshBoxView *ramPill = [[MeshBoxView alloc] initWithFrame:NSMakeRect(114, 12, 86, 20)];
    ramPill.cornerRadius = 10.0;
    ramPill.fillColor = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.15],
        [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.20]
    );
    ramPill.strokeColor = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.02 green:0.59 blue:0.41 alpha:0.30],
        [NSColor colorWithSRGBRed:0.20 green:0.83 blue:0.60 alpha:0.36]
    );
    [root addSubview:ramPill];

    MeshBoxView *ramDot = [[MeshBoxView alloc] initWithFrame:NSMakeRect(7, 7, 6, 6)];
    ramDot.cornerRadius = 3.0;
    ramDot.fillColor = [NSColor systemGreenColor];
    [ramPill addSubview:ramDot];

    self.miniRamLabel = mesh_label(@"轻量 -- MB", 10.5, NSFontWeightMedium, emeraldText, YES);
    self.miniRamLabel.frame = NSMakeRect(17, 2.5, 66, 15);
    [ramPill addSubview:self.miniRamLabel];

    // Header icon buttons
    CGFloat iconY = 9.0;
    self.miniAutostartBtn = [self makeIconButtonAt:NSMakeRect(kMiniWidth - 122, iconY, 26, 26)
                                            symbol:@"paperplane"
                                           tooltip:@"开启/关闭开机静默自启"
                                             onTap:^{
        BOOL cur = [weakSelf.latestState[@"autostartEnabled"] boolValue];
        mesh_emit_action(@{ @"action": @"set_autostart", @"enabled": @(!cur) });
    }];
    [root addSubview:self.miniAutostartBtn];

    self.miniPinBtn = [self makeIconButtonAt:NSMakeRect(kMiniWidth - 94, iconY, 26, 26)
                                      symbol:@"pin.slash"
                                     tooltip:@"置顶悬浮（失焦不收起）"
                                       onTap:^{
        BOOL next = !weakSelf.miniPinned;
        weakSelf.miniPinned = next;
        mesh_emit_action(@{ @"action": @"set_pref", @"miniPinned": @(next) });
        [weakSelf showToast:next ? @"已固定悬浮在桌面前方" : @"已取消固定（点击外部自动收起）" isError:NO];
        [weakSelf updateHeaderButtons];
    }];
    [root addSubview:self.miniPinBtn];

    MeshActionButton *fullIconBtn = [self makeIconButtonAt:NSMakeRect(kMiniWidth - 66, iconY, 26, 26)
                                                    symbol:@"arrow.up.left.and.arrow.down.right"
                                                   tooltip:@"打开完整控制窗口"
                                                     onTap:^{
        [weakSelf hideMiniPanel];
        mesh_emit_action(@{ @"action": @"open_main" });
    }];
    [root addSubview:fullIconBtn];

    MeshActionButton *closeBtn = [self makeIconButtonAt:NSMakeRect(kMiniWidth - 38, iconY, 26, 26)
                                                 symbol:@"xmark"
                                                tooltip:@"收起至菜单栏"
                                                  onTap:^{ [weakSelf hideMiniPanel]; }];
    [root addSubview:closeBtn];

    MeshBoxView *headerSep = [[MeshBoxView alloc] initWithFrame:NSMakeRect(0, 44, kMiniWidth, 1)];
    headerSep.fillColor = hairlineColor;
    [root addSubview:headerSep];

    // ---- 2. Hero KVM Card (54..156, h=102) ----
    self.miniHeroCard = [[MeshBoxView alloc] initWithFrame:NSMakeRect(10, 54, kMiniWidth - 20, 102)];
    self.miniHeroCard.cornerRadius = 12.0;
    [root addSubview:self.miniHeroCard];

    self.miniHeroIconBox = [[MeshBoxView alloc] initWithFrame:NSMakeRect(12, 12, 30, 30)];
    self.miniHeroIconBox.cornerRadius = 8.0;
    [self.miniHeroCard addSubview:self.miniHeroIconBox];

    self.miniHeroIconView = [[NSImageView alloc] initWithFrame:NSMakeRect(6, 6, 18, 18)];
    self.miniHeroIconView.image = mesh_symbol(@"scope", 15, NSFontWeightMedium, emeraldText);
    [self.miniHeroIconBox addSubview:self.miniHeroIconView];

    NSTextField *heroSub = mesh_label(@"KVM 跨屏焦点", 11.0, NSFontWeightMedium, NSColor.secondaryLabelColor, NO);
    heroSub.frame = NSMakeRect(50, 10, 82, 15);
    [self.miniHeroCard addSubview:heroSub];

    self.miniOnlineLabel = mesh_label(@"1/1 在线", 10.5, NSFontWeightMedium, emeraldText, YES);
    self.miniOnlineLabel.frame = NSMakeRect(132, 10, 90, 15);
    [self.miniHeroCard addSubview:self.miniOnlineLabel];

    self.miniFocusedNameLabel = mesh_label(@"MeshDesk", 13.5, NSFontWeightSemibold, NSColor.labelColor, NO);
    self.miniFocusedNameLabel.frame = NSMakeRect(50, 27, 194, 19);
    [self.miniHeroCard addSubview:self.miniFocusedNameLabel];

    self.miniFocusedSlotBox = [[MeshBoxView alloc] initWithFrame:NSMakeRect(230, 27, 30, 19)];
    self.miniFocusedSlotBox.cornerRadius = 5.0;
    self.miniFocusedSlotBox.fillColor = btnNormal;
    self.miniFocusedSlotBox.strokeColor = btnBorder;
    [self.miniHeroCard addSubview:self.miniFocusedSlotBox];

    self.miniFocusedSlotLabel = mesh_label(@"⌥1", 10.5, NSFontWeightSemibold, NSColor.labelColor, YES);
    self.miniFocusedSlotLabel.alignment = NSTextAlignmentCenter;
    self.miniFocusedSlotLabel.frame = NSMakeRect(0, 2, 30, 15);
    [self.miniFocusedSlotBox addSubview:self.miniFocusedSlotLabel];

    self.miniKvmSwitch = [[NSSwitch alloc] initWithFrame:NSMakeRect(kMiniWidth - 20 - 50, 16, 40, 24)];
    self.miniKvmSwitch.controlSize = NSControlSizeSmall;
    self.miniKvmSwitch.target = self;
    self.miniKvmSwitch.action = @selector(onKvmSwitchChanged:);
    [self.miniHeroCard addSubview:self.miniKvmSwitch];

    MeshBoxView *heroDiv = [[MeshBoxView alloc] initWithFrame:NSMakeRect(12, 58, kMiniWidth - 44, 1)];
    heroDiv.fillColor = hairlineColor;
    [self.miniHeroCard addSubview:heroDiv];

    NSTextField *hint = mesh_label(@"1-9 切焦点 · 连按3次 Esc 回本机", 10.5, NSFontWeightRegular, NSColor.secondaryLabelColor, YES);
    hint.frame = NSMakeRect(12, 72, 220, 16);
    [self.miniHeroCard addSubview:hint];

    MeshActionButton *panicBtn = [[MeshActionButton alloc] initWithFrame:NSMakeRect(kMiniWidth - 20 - 90, 67, 78, 24)];
    panicBtn.btnRadius = 6.0;
    panicBtn.normalBg = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.12],
        [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.18]
    );
    panicBtn.hoverBg = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.22],
        [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.28]
    );
    panicBtn.borderCol = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.86 green:0.15 blue:0.15 alpha:0.30],
        [NSColor colorWithSRGBRed:0.97 green:0.44 blue:0.44 alpha:0.36]
    );
    NSColor *dangerText = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.73 green:0.11 blue:0.11 alpha:1.0],
        [NSColor colorWithSRGBRed:0.99 green:0.65 blue:0.65 alpha:1.0]
    );
    panicBtn.attributedTitle = [[NSAttributedString alloc] initWithString:@"Panic 释放"
                                                               attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:11.0 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: dangerText
    }];
    panicBtn.onTap = ^{
        mesh_emit_action(@{ @"action": @"panic" });
        [weakSelf showToast:@"Panic 已释放全部按键并暂停 KVM" isError:NO];
    };
    [self.miniHeroCard addSubview:panicBtn];

    // ---- 3. Device Switcher Card (164..364, h=200 — fits 3 nodes cleanly without scrollbar) ----
    MeshBoxView *devCard = [[MeshBoxView alloc] initWithFrame:NSMakeRect(10, 164, kMiniWidth - 20, 200)];
    devCard.cornerRadius = 12.0;
    devCard.fillColor = cardFill;
    devCard.strokeColor = cardStroke;
    [root addSubview:devCard];

    NSTextField *devTitle = mesh_label(@"设备切换与远程终端", 10.5, NSFontWeightSemibold, NSColor.secondaryLabelColor, NO);
    devTitle.frame = NSMakeRect(12, 10, 180, 15);
    [devCard addSubview:devTitle];

    MeshActionButton *pairBtn = [[MeshActionButton alloc] initWithFrame:NSMakeRect(kMiniWidth - 20 - 58, 6, 48, 22)];
    pairBtn.btnRadius = 5.0;
    pairBtn.hoverBg = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.14],
        [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.22]
    );
    pairBtn.attributedTitle = [[NSAttributedString alloc] initWithString:@"+ 配对"
                                                              attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:11.0 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: NSColor.controlAccentColor
    }];
    pairBtn.onTap = ^{
        [weakSelf hideMiniPanel];
        mesh_emit_action(@{ @"action": @"open_main", @"openAction": @"pairing" });
    };
    [devCard addSubview:pairBtn];

    self.miniDevicesScroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(8, 30, kMiniWidth - 36, 162)];
    self.miniDevicesScroll.drawsBackground = NO;
    self.miniDevicesScroll.borderType = NSNoBorder;
    self.miniDevicesScroll.hasVerticalScroller = YES;
    self.miniDevicesScroll.autohidesScrollers = YES;
    self.miniDevicesScroll.scrollerStyle = NSScrollerStyleOverlay;
    self.miniDevicesDoc = [[MeshFlippedView alloc] initWithFrame:NSMakeRect(0, 0, kMiniWidth - 36, 162)];
    self.miniDevicesScroll.documentView = self.miniDevicesDoc;
    [devCard addSubview:self.miniDevicesScroll];

    // ---- 4. Clipboard Sync Card (372..478, h=106) ----
    MeshBoxView *clipCard = [[MeshBoxView alloc] initWithFrame:NSMakeRect(10, 372, kMiniWidth - 20, 106)];
    clipCard.cornerRadius = 12.0;
    clipCard.fillColor = cardFill;
    clipCard.strokeColor = cardStroke;
    [root addSubview:clipCard];

    NSImageView *clipIcon = [[NSImageView alloc] initWithFrame:NSMakeRect(12, 12, 13, 13)];
    clipIcon.image = mesh_symbol(@"doc.on.clipboard", 11, NSFontWeightMedium, NSColor.controlAccentColor);
    [clipCard addSubview:clipIcon];

    NSTextField *clipTitle = mesh_label(@"剪贴板同步", 10.5, NSFontWeightSemibold, NSColor.secondaryLabelColor, NO);
    clipTitle.frame = NSMakeRect(29, 11, 76, 15);
    [clipCard addSubview:clipTitle];

    self.miniClipSeg = [NSSegmentedControl segmentedControlWithLabels:@[@"双向", @"仅发", @"暂停"]
                                                         trackingMode:NSSegmentSwitchTrackingSelectOne
                                                               target:self
                                                               action:@selector(onClipSegChanged:)];
    self.miniClipSeg.controlSize = NSControlSizeSmall;
    self.miniClipSeg.frame = NSMakeRect(kMiniWidth - 20 - 160, 7, 148, 22);
    self.miniClipSeg.selectedSegment = 0;
    [clipCard addSubview:self.miniClipSeg];

    self.miniClipDot = [[MeshBoxView alloc] initWithFrame:NSMakeRect(12, 42, 6, 6)];
    self.miniClipDot.cornerRadius = 3.0;
    self.miniClipDot.fillColor = NSColor.systemGreenColor;
    [clipCard addSubview:self.miniClipDot];

    self.miniClipStatusLabel = mesh_label(@"⌘C / Ctrl+C 自动双向同步（文本与图片）", 10.5, NSFontWeightRegular, NSColor.secondaryLabelColor, NO);
    self.miniClipStatusLabel.frame = NSMakeRect(23, 37, 250, 15);
    [clipCard addSubview:self.miniClipStatusLabel];

    MeshActionButton *histBtn = [[MeshActionButton alloc] initWithFrame:NSMakeRect(kMiniWidth - 20 - 44, 34, 34, 20)];
    histBtn.btnRadius = 4.0;
    histBtn.attributedTitle = [[NSAttributedString alloc] initWithString:@"历史"
                                                              attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:10.5 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: NSColor.controlAccentColor
    }];
    histBtn.onTap = ^{
        [weakSelf hideMiniPanel];
        mesh_emit_action(@{ @"action": @"open_main", @"view": @"clipboard" });
    };
    [clipCard addSubview:histBtn];

    MeshBoxView *clipPreview = [[MeshBoxView alloc] initWithFrame:NSMakeRect(10, 60, kMiniWidth - 40, 34)];
    clipPreview.cornerRadius = 8.0;
    clipPreview.fillColor = mesh_dynamic_color(
        [NSColor colorWithWhite:1.0 alpha:0.26],
        [NSColor colorWithWhite:0.0 alpha:0.20]
    );
    clipPreview.strokeColor = cardStroke;
    [clipCard addSubview:clipPreview];

    self.miniClipTextLabel = mesh_label(@"任意设备复制文本或截图后将自动同步到这里", 11.0, NSFontWeightRegular, NSColor.secondaryLabelColor, YES);
    self.miniClipTextLabel.frame = NSMakeRect(9, 9, 178, 16);
    [clipPreview addSubview:self.miniClipTextLabel];

    self.miniClipOriginLabel = mesh_label(@"", 10.0, NSFontWeightRegular, NSColor.tertiaryLabelColor, NO);
    self.miniClipOriginLabel.alignment = NSTextAlignmentRight;
    self.miniClipOriginLabel.frame = NSMakeRect(188, 9, 64, 15);
    [clipPreview addSubview:self.miniClipOriginLabel];

    self.miniClipActionBtn = [[MeshActionButton alloc] initWithFrame:NSMakeRect(kMiniWidth - 40 - 54, 5, 46, 24)];
    self.miniClipActionBtn.btnRadius = 6.0;
    self.miniClipActionBtn.normalBg = btnNormal;
    self.miniClipActionBtn.hoverBg = btnHover;
    self.miniClipActionBtn.borderCol = btnBorder;
    self.miniClipActionBtn.attributedTitle = [[NSAttributedString alloc] initWithString:@"复制"
                                                                             attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:11.0 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: NSColor.labelColor
    }];
    self.miniClipActionBtn.hidden = YES;
    self.miniClipActionBtn.onTap = ^{
        if ([weakSelf.latestClipKind isEqualToString:@"text"] && weakSelf.latestClipText.length > 0) {
            NSPasteboard *pb = [NSPasteboard generalPasteboard];
            [pb clearContents];
            [pb setString:weakSelf.latestClipText forType:NSPasteboardTypeString];
            [weakSelf showToast:@"已复制到本机剪贴板" isError:NO];
        } else {
            [weakSelf hideMiniPanel];
            mesh_emit_action(@{ @"action": @"open_main", @"view": @"clipboard" });
        }
    };
    [clipPreview addSubview:self.miniClipActionBtn];

    // ---- 5. Footer (486..532, h=46) ----
    MeshBoxView *footerSep = [[MeshBoxView alloc] initWithFrame:NSMakeRect(0, 486, kMiniWidth, 1)];
    footerSep.fillColor = hairlineColor;
    [root addSubview:footerSep];

    MeshActionButton *openFullBtn = [[MeshActionButton alloc] initWithFrame:NSMakeRect(10, 495, 198, 28)];
    openFullBtn.btnRadius = 7.0;
    openFullBtn.normalBg = btnNormal;
    openFullBtn.hoverBg = btnHover;
    openFullBtn.borderCol = btnBorder;
    openFullBtn.attributedTitle = [[NSAttributedString alloc] initWithString:@"完整控制台"
                                                                  attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:12.0 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: NSColor.labelColor
    }];
    openFullBtn.onTap = ^{
        [weakSelf hideMiniPanel];
        mesh_emit_action(@{ @"action": @"open_main" });
    };
    [root addSubview:openFullBtn];

    self.miniVersionBtn = [[MeshActionButton alloc] initWithFrame:NSMakeRect(216, 495, 94, 28)];
    self.miniVersionBtn.btnRadius = 7.0;
    self.miniVersionBtn.normalBg = btnNormal;
    self.miniVersionBtn.hoverBg = btnHover;
    self.miniVersionBtn.borderCol = btnBorder;
    self.miniVersionBtn.toolTip = @"检查应用更新";
    self.miniVersionBtn.attributedTitle = [[NSAttributedString alloc] initWithString:@"v0.1.14"
                                                                          attributes:@{
        NSFontAttributeName: [NSFont monospacedSystemFontOfSize:11.0 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: NSColor.secondaryLabelColor
    }];
    self.miniVersionBtn.onTap = ^{
        [weakSelf hideMiniPanel];
        mesh_emit_action(@{ @"action": @"open_main", @"openAction": @"updates" });
    };
    [root addSubview:self.miniVersionBtn];

    MeshActionButton *quitBtn = [self makeIconButtonAt:NSMakeRect(318, 495, 28, 28)
                                                symbol:@"power"
                                               tooltip:@"彻底退出 MeshDesk"
                                                 onTap:^{
        mesh_emit_action(@{ @"action": @"quit" });
    }];
    quitBtn.hoverBg = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.18],
        [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.24]
    );
    [root addSubview:quitBtn];

    // ---- 6. Inline Toast overlay ----
    self.miniToastBox = [[MeshBoxView alloc] initWithFrame:NSMakeRect(28, 452, kMiniWidth - 56, 28)];
    self.miniToastBox.cornerRadius = 14.0;
    self.miniToastBox.fillColor = mesh_dynamic_color(
        [NSColor colorWithWhite:0.98 alpha:0.94],
        [NSColor colorWithSRGBRed:0.12 green:0.14 blue:0.18 alpha:0.94]
    );
    self.miniToastBox.strokeColor = cardStroke;
    self.miniToastBox.alphaValue = 0.0;
    self.miniToastBox.hidden = YES;
    [root addSubview:self.miniToastBox];

    self.miniToastLabel = mesh_label(@"", 11.0, NSFontWeightMedium, NSColor.labelColor, NO);
    self.miniToastLabel.alignment = NSTextAlignmentCenter;
    self.miniToastLabel.frame = NSMakeRect(10, 6, kMiniWidth - 76, 16);
    [self.miniToastBox addSubview:self.miniToastLabel];

    self.miniPanel = panel;
}

- (MeshActionButton *)makeIconButtonAt:(NSRect)frame symbol:(NSString *)sym tooltip:(NSString *)tip onTap:(void (^)(void))tap {
    MeshActionButton *btn = [[MeshActionButton alloc] initWithFrame:frame];
    btn.btnRadius = 6.0;
    btn.image = mesh_symbol(sym, 12.5, NSFontWeightMedium, NSColor.secondaryLabelColor);
    btn.imagePosition = NSImageOnly;
    btn.toolTip = tip;
    btn.hoverBg = mesh_dynamic_color(
        [NSColor colorWithWhite:1.0 alpha:0.46],
        [NSColor colorWithWhite:1.0 alpha:0.14]
    );
    btn.onTap = tap;
    return btn;
}

- (void)onKvmSwitchChanged:(NSSwitch *)sender {
    BOOL enabled = (sender.state == NSControlStateValueOn);
    mesh_emit_action(@{ @"action": @"toggle_kvm", @"enabled": @(enabled) });
    [self showToast:enabled ? @"KVM 已开启" : @"KVM 已暂停" isError:NO];
}

- (void)onClipSegChanged:(NSSegmentedControl *)sender {
    NSArray *modes = @[@"bidirectional", @"send_only", @"paused"];
    NSArray *labels = @[@"双向同步", @"仅发", @"暂停"];
    NSInteger idx = sender.selectedSegment;
    if (idx < 0 || idx >= (NSInteger)modes.count) return;
    mesh_emit_action(@{ @"action": @"set_clipboard_mode", @"mode": modes[idx] });
    [self showToast:[NSString stringWithFormat:@"本机剪贴板 → %@", labels[idx]] isError:NO];
}

- (void)updateHeaderButtons {
    BOOL autostart = [self.latestState[@"autostartEnabled"] boolValue];
    self.miniAutostartBtn.image = mesh_symbol(autostart ? @"paperplane.fill" : @"paperplane",
                                              12.5, NSFontWeightMedium,
                                              autostart ? NSColor.controlAccentColor : NSColor.secondaryLabelColor);
    self.miniAutostartBtn.normalBg = autostart
        ? mesh_dynamic_color([NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.16],
                             [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.24])
        : nil;
    self.miniAutostartBtn.needsDisplay = YES;

    self.miniPinBtn.image = mesh_symbol(self.miniPinned ? @"pin.fill" : @"pin.slash",
                                        12.5, NSFontWeightMedium,
                                        self.miniPinned ? NSColor.controlAccentColor : NSColor.secondaryLabelColor);
    self.miniPinBtn.normalBg = self.miniPinned
        ? mesh_dynamic_color([NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.16],
                             [NSColor colorWithSRGBRed:0.23 green:0.51 blue:0.96 alpha:0.24])
        : nil;
    self.miniPinBtn.needsDisplay = YES;
}

- (void)refreshMiniFromState:(NSDictionary *)st {
    if (!st) return;
    self.miniPinned = [st[@"miniPinned"] boolValue];
    double rss = [st[@"processRssMb"] doubleValue];
    self.miniRamLabel.stringValue = [NSString stringWithFormat:@"轻量 %.0f MB", rss];

    [self updateHeaderButtons];

    BOOL kvmEnabled = [st[@"kvmEnabled"] boolValue];
    NSInteger onlineCount = [st[@"onlineCount"] integerValue];
    NSArray *nodes = st[@"nodes"] ?: @[];
    self.miniOnlineLabel.stringValue = [NSString stringWithFormat:@"%ld/%lu 在线", (long)onlineCount, (unsigned long)nodes.count];
    self.miniFocusedNameLabel.stringValue = st[@"focusedName"] ?: @"未聚焦";
    self.miniKvmSwitch.state = kvmEnabled ? NSControlStateValueOn : NSControlStateValueOff;

    NSColor *emeraldText = mesh_dynamic_color(
        [NSColor colorWithSRGBRed:0.02 green:0.47 blue:0.34 alpha:1.0],
        [NSColor colorWithSRGBRed:0.43 green:0.91 blue:0.72 alpha:1.0]
    );
    if (kvmEnabled) {
        self.miniHeroCard.fillColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.14],
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.16]
        );
        self.miniHeroCard.strokeColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.02 green:0.59 blue:0.41 alpha:0.30],
            [NSColor colorWithSRGBRed:0.20 green:0.83 blue:0.60 alpha:0.36]
        );
        self.miniHeroIconBox.fillColor = mesh_dynamic_color(
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.18],
            [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.22]
        );
        self.miniHeroIconBox.strokeColor = self.miniHeroCard.strokeColor;
        self.miniHeroIconView.image = mesh_symbol(@"scope", 15, NSFontWeightMedium, emeraldText);
    } else {
        self.miniHeroCard.fillColor = mesh_dynamic_color(
            [NSColor colorWithWhite:1.0 alpha:0.32],
            [NSColor colorWithWhite:1.0 alpha:0.075]
        );
        self.miniHeroCard.strokeColor = mesh_dynamic_color(
            [NSColor colorWithWhite:0.0 alpha:0.09],
            [NSColor colorWithWhite:1.0 alpha:0.12]
        );
        self.miniHeroIconBox.fillColor = mesh_dynamic_color(
            [NSColor colorWithWhite:0.0 alpha:0.06],
            [NSColor colorWithWhite:1.0 alpha:0.08]
        );
        self.miniHeroIconBox.strokeColor = self.miniHeroCard.strokeColor;
        self.miniHeroIconView.image = mesh_symbol(@"scope", 15, NSFontWeightMedium, NSColor.secondaryLabelColor);
    }

    NSNumber *focusedSlot = [st[@"focusedSlot"] isKindOfClass:[NSNumber class]] ? st[@"focusedSlot"] : nil;
    if (focusedSlot != nil) {
        NSString *fname = st[@"focusedName"] ?: @"未聚焦";
        NSSize fsz = [fname sizeWithAttributes:@{ NSFontAttributeName: self.miniFocusedNameLabel.font }];
        CGFloat fw = MIN(194.0, ceil(fsz.width) + 2.0);
        self.miniFocusedNameLabel.frame = NSMakeRect(50, 27, fw, 19);
        self.miniFocusedSlotBox.frame = NSMakeRect(50 + fw + 6.0, 27, 30, 19);
        self.miniFocusedSlotLabel.stringValue = [NSString stringWithFormat:@"⌥%@", focusedSlot];
        self.miniFocusedSlotBox.hidden = NO;
    } else {
        self.miniFocusedNameLabel.frame = NSMakeRect(50, 27, 224, 19);
        self.miniFocusedSlotBox.hidden = YES;
    }

    // Rebuild device rows
    for (NSView *sub in [self.miniDevicesDoc.subviews copy]) {
        [sub removeFromSuperview];
    }
    CGFloat rowW = self.miniDevicesScroll.bounds.size.width;
    CGFloat rowH = 48.0;
    CGFloat gap = 6.0;
    CGFloat y = 0.0;
    __weak typeof(self) weakSelf = self;
    for (NSDictionary *n in nodes) {
        MeshDeviceRowView *row = [[MeshDeviceRowView alloc] initWithFrame:NSMakeRect(0, y, rowW, rowH)];
        row.nodeId = n[@"nodeId"] ?: @"";
        row.nodeName = n[@"name"] ?: @"Node";
        row.online = [n[@"online"] boolValue];
        row.isLocal = [n[@"isLocal"] boolValue];
        row.isFocused = [n[@"focused"] boolValue];
        row.kvmEnabled = kvmEnabled;

        // OS icon badge
        MeshBoxView *iconBox = [[MeshBoxView alloc] initWithFrame:NSMakeRect(9, 12, 24, 24)];
        iconBox.cornerRadius = 6.0;
        iconBox.fillColor = (row.isFocused && kvmEnabled)
            ? mesh_dynamic_color([NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.18],
                                 [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.24])
            : mesh_dynamic_color([NSColor colorWithWhite:0.0 alpha:0.06],
                                 [NSColor colorWithWhite:1.0 alpha:0.10]);
        iconBox.strokeColor = mesh_dynamic_color([NSColor colorWithWhite:0.0 alpha:0.10],
                                                 [NSColor colorWithWhite:1.0 alpha:0.14]);
        [row addSubview:iconBox];

        NSImageView *osImg = [[NSImageView alloc] initWithFrame:NSMakeRect(4, 4, 16, 16)];
        osImg.image = mesh_symbol(mesh_os_symbol_name(n[@"os"]), 12, NSFontWeightMedium,
                                  (row.isFocused && kvmEnabled) ? emeraldText : NSColor.labelColor);
        [iconBox addSubview:osImg];

        // Status dot
        MeshBoxView *dot = [[MeshBoxView alloc] initWithFrame:NSMakeRect(27, 30, 8, 8)];
        dot.cornerRadius = 4.0;
        dot.fillColor = row.online ? NSColor.systemGreenColor : NSColor.tertiaryLabelColor;
        dot.strokeColor = mesh_dynamic_color([NSColor colorWithWhite:1.0 alpha:0.90],
                                             [NSColor colorWithWhite:0.12 alpha:0.90]);
        dot.strokeWidth = 1.5;
        [row addSubview:dot];

        // Name + local tag + slot
        NSTextField *nameLbl = mesh_label(row.nodeName, 12.0, NSFontWeightMedium, NSColor.labelColor, NO);
        CGFloat nameMaxW = row.isLocal ? 170.0 : 206.0;
        NSSize nameSz = [row.nodeName sizeWithAttributes:@{ NSFontAttributeName: nameLbl.font }];
        CGFloat nameW = MIN(nameMaxW, ceil(nameSz.width) + 2.0);
        nameLbl.frame = NSMakeRect(42, 7, nameW, 16);
        [row addSubview:nameLbl];

        if (row.isLocal) {
            MeshBoxView *localTag = [[MeshBoxView alloc] initWithFrame:NSMakeRect(46 + nameW, 8, 30, 15)];
            localTag.cornerRadius = 4.0;
            localTag.fillColor = mesh_dynamic_color([NSColor colorWithWhite:0.0 alpha:0.07],
                                                    [NSColor colorWithWhite:1.0 alpha:0.11]);
            localTag.strokeColor = mesh_dynamic_color([NSColor colorWithWhite:0.0 alpha:0.10],
                                                      [NSColor colorWithWhite:1.0 alpha:0.14]);
            NSTextField *lt = mesh_label(@"本机", 9.5, NSFontWeightMedium, NSColor.secondaryLabelColor, NO);
            lt.alignment = NSTextAlignmentCenter;
            lt.frame = NSMakeRect(0, 1, 30, 13);
            [localTag addSubview:lt];
            [row addSubview:localTag];
        }

        NSNumber *slot = [n[@"slot"] isKindOfClass:[NSNumber class]] ? n[@"slot"] : nil;
        if (slot != nil) {
            NSTextField *sl = mesh_label([NSString stringWithFormat:@"⌥%@", slot], 10.0, NSFontWeightRegular, NSColor.secondaryLabelColor, YES);
            sl.alignment = NSTextAlignmentRight;
            sl.frame = NSMakeRect(rowW - 64, 8, 28, 14);
            [row addSubview:sl];
        }

        // Subtitle: OS/RTT + CPU + GPU
        NSString *sub = n[@"subtitle"] ?: mesh_os_label(n[@"os"]);
        NSTextField *subLbl = mesh_label(sub, 10.5, NSFontWeightRegular, NSColor.secondaryLabelColor, YES);
        subLbl.frame = NSMakeRect(42, 25, rowW - 84, 15);
        [row addSubview:subLbl];

        // Drop indicator badge (shown during file drag-over)
        NSTextField *dropLbl = mesh_label(@"松开直传", 10.5, NSFontWeightSemibold, NSColor.systemBlueColor, NO);
        dropLbl.alignment = NSTextAlignmentRight;
        dropLbl.frame = NSMakeRect(rowW - 66, 16, 56, 16);
        dropLbl.hidden = YES;
        row.dropBadge = dropLbl;
        [row addSubview:dropLbl];

        // Terminal quick button
        NSString *capturedId = row.nodeId;
        MeshActionButton *termBtn = [self makeIconButtonAt:NSMakeRect(rowW - 32, 11, 24, 24)
                                                    symbol:@"terminal"
                                                   tooltip:[NSString stringWithFormat:@"打开 %@ 终端", row.nodeName]
                                                     onTap:^{
            [weakSelf hideMiniPanel];
            mesh_emit_action(@{
                @"action": @"open_main",
                @"view": @"terminal",
                @"nodeId": capturedId ?: @"",
                @"openAction": @"terminal"
            });
        }];
        row.termBtn = termBtn;
        [row addSubview:termBtn];

        [row refreshAppearance];
        [self.miniDevicesDoc addSubview:row];
        y += rowH + gap;
    }
    CGFloat docH = MAX(self.miniDevicesScroll.bounds.size.height, y);
    self.miniDevicesDoc.frame = NSMakeRect(0, 0, rowW, docH);

    // Clipboard section
    NSString *clipMode = st[@"localClipMode"] ?: @"bidirectional";
    if ([clipMode isEqualToString:@"bidirectional"]) {
        self.miniClipSeg.selectedSegment = 0;
        self.miniClipDot.fillColor = NSColor.systemGreenColor;
        self.miniClipStatusLabel.stringValue = @"⌘C / Ctrl+C 自动双向同步（文本与图片）";
    } else if ([clipMode isEqualToString:@"send_only"]) {
        self.miniClipSeg.selectedSegment = 1;
        self.miniClipDot.fillColor = NSColor.systemGreenColor;
        self.miniClipStatusLabel.stringValue = @"仅自动同步本机复制到其他设备";
    } else {
        self.miniClipSeg.selectedSegment = 2;
        self.miniClipDot.fillColor = NSColor.tertiaryLabelColor;
        self.miniClipStatusLabel.stringValue = @"已暂停自动监听系统剪贴板";
    }

    NSDictionary *latestClip = [st[@"latestClip"] isKindOfClass:[NSDictionary class]] ? st[@"latestClip"] : nil;
    if (latestClip) {
        self.latestClipKind = latestClip[@"kind"] ?: @"text";
        self.latestClipText = latestClip[@"rawText"] ?: @"";
        self.miniClipTextLabel.stringValue = latestClip[@"preview"] ?: @"";
        self.miniClipTextLabel.textColor = NSColor.labelColor;
        self.miniClipOriginLabel.stringValue = latestClip[@"origin"] ?: @"";
        self.miniClipActionBtn.hidden = NO;
        NSString *btnTitle = [self.latestClipKind isEqualToString:@"text"] ? @"复制" : @"查看";
        self.miniClipActionBtn.attributedTitle = [[NSAttributedString alloc] initWithString:btnTitle
                                                                                 attributes:@{
            NSFontAttributeName: [NSFont systemFontOfSize:11.0 weight:NSFontWeightMedium],
            NSForegroundColorAttributeName: NSColor.labelColor
        }];
    } else {
        self.latestClipKind = nil;
        self.latestClipText = nil;
        self.miniClipTextLabel.stringValue = @"任意设备复制文本或截图后将自动同步到这里";
        self.miniClipTextLabel.textColor = NSColor.secondaryLabelColor;
        self.miniClipOriginLabel.stringValue = @"";
        self.miniClipActionBtn.hidden = YES;
    }

    NSString *ver = st[@"version"] ?: @"0.1.14";
    self.miniVersionBtn.attributedTitle = [[NSAttributedString alloc] initWithString:[NSString stringWithFormat:@"v%@", ver]
                                                                          attributes:@{
        NSFontAttributeName: [NSFont monospacedSystemFontOfSize:11.0 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: NSColor.secondaryLabelColor
    }];
}

- (void)showToast:(NSString *)message isError:(BOOL)isError {
    if (!message || message.length == 0) return;
    [self.miniToastTimer invalidate];
    self.miniToastLabel.stringValue = message;
    self.miniToastBox.strokeColor = isError
        ? [NSColor colorWithSRGBRed:0.94 green:0.27 blue:0.27 alpha:0.45]
        : [NSColor colorWithSRGBRed:0.06 green:0.73 blue:0.51 alpha:0.40];
    self.miniToastBox.hidden = NO;
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *ctx) {
        ctx.duration = 0.14;
        self.miniToastBox.animator.alphaValue = 1.0;
    } completionHandler:nil];

    __weak typeof(self) weakSelf = self;
    self.miniToastTimer = [NSTimer scheduledTimerWithTimeInterval:2.1 repeats:NO block:^(NSTimer * _Nonnull timer) {
        [NSAnimationContext runAnimationGroup:^(NSAnimationContext *ctx) {
            ctx.duration = 0.22;
            weakSelf.miniToastBox.animator.alphaValue = 0.0;
        } completionHandler:^{
            weakSelf.miniToastBox.hidden = YES;
        }];
    }];
}

- (void)positionMiniPanelUnderTray {
    NSStatusBarButton *btn = self.statusItem.button;
    NSScreen *screen = btn.window.screen ?: [NSScreen mainScreen];
    if (!screen) return;
    NSRect vf = screen.visibleFrame;
    CGFloat x = NSMaxX(vf) - kMiniWidth - 14.0;
    CGFloat y = NSMaxY(vf) - kMiniHeight - 8.0;
    if (btn && btn.window) {
        NSRect btnRect = [btn.window convertRectToScreen:btn.frame];
        x = NSMidX(btnRect) - kMiniWidth / 2.0;
        y = NSMinY(btnRect) - kMiniHeight - 6.0;
    }
    x = MIN(MAX(x, NSMinX(vf) + 10.0), NSMaxX(vf) - kMiniWidth - 10.0);
    y = MIN(MAX(y, NSMinY(vf) + 10.0), NSMaxY(vf) - kMiniHeight - 6.0);
    [self.miniPanel setFrameOrigin:NSMakePoint(round(x), round(y))];
}

- (void)showMiniPanel {
    if (self.latestState) {
        [self refreshMiniFromState:self.latestState];
    }
    [self positionMiniPanelUnderTray];
    self.miniOpenedAt = [NSDate timeIntervalSinceReferenceDate];
    [self.miniPanel makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
    [self.miniPanel invalidateShadow];
    mesh_emit_action(@{ @"action": @"mini_opened" });
}

- (void)hideMiniPanel {
    gMiniDragActive = NO;
    if (self.miniPanel.isVisible) {
        [self.miniPanel orderOut:nil];
        mesh_emit_action(@{ @"action": @"mini_closed" });
    }
}

- (void)toggleMiniPanel {
    if (self.miniPanel.isVisible) {
        [self hideMiniPanel];
    } else {
        [self showMiniPanel];
    }
}

- (void)windowDidResignKey:(NSNotification *)notification {
    if (notification.object == self.miniPanel && !self.miniPinned) {
        NSTimeInterval elapsed = [NSDate timeIntervalSinceReferenceDate] - self.miniOpenedAt;
        if (elapsed > 0.22) {
            [self hideMiniPanel];
        }
    }
}

- (void)applyStateJson:(NSString *)json {
    if (!json || json.length == 0) return;
    NSData *data = [json dataUsingEncoding:NSUTF8StringEncoding];
    NSError *err = nil;
    NSDictionary *st = [NSJSONSerialization JSONObjectWithData:data options:0 error:&err];
    if (![st isKindOfClass:[NSDictionary class]] || err) return;
    self.latestState = st;

    BOOL kvmEnabled = [st[@"kvmEnabled"] boolValue];
    NSStatusBarButton *btn = self.statusItem.button;
    if (btn) {
        btn.image = kvmEnabled ? self.trayActiveIcon : self.trayPausedIcon;
        double rss = [st[@"processRssMb"] doubleValue];
        btn.toolTip = [NSString stringWithFormat:@"MeshDesk · %@ (%.0f MB)",
                       kvmEnabled ? @"KVM 运行中" : @"KVM 已暂停", rss];
    }
    [self rebuildTrayMenuFromState:st];
    if (self.miniPanel.isVisible && !gMiniDragActive) {
        [self refreshMiniFromState:st];
    }
}

@end

// ---------------------------------------------------------------------------
// C ABI Exports called from Rust (`macos_bridge.rs`)
// ---------------------------------------------------------------------------

void mesh_native_init(const uint8_t *tray_active_png,
                      size_t tray_active_len,
                      const uint8_t *tray_paused_png,
                      size_t tray_paused_len,
                      const uint8_t *app_icon_png,
                      size_t app_icon_len,
                      MeshActionCallback cb) {
    @autoreleasepool {
        @try {
            gActionCallback = cb;
            [NSApplication sharedApplication];
            [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
            NSData *activeData = (tray_active_png && tray_active_len > 0)
                ? [NSData dataWithBytes:tray_active_png length:tray_active_len] : nil;
            NSData *pausedData = (tray_paused_png && tray_paused_len > 0)
                ? [NSData dataWithBytes:tray_paused_png length:tray_paused_len] : nil;
            NSData *iconData = (app_icon_png && app_icon_len > 0)
                ? [NSData dataWithBytes:app_icon_png length:app_icon_len] : nil;
            gController = [[MeshNativeController alloc] initWithTrayActive:activeData
                                                                trayPaused:pausedData
                                                                   appIcon:iconData];
        } @catch (NSException *ex) {
            fprintf(stderr, "[meshdesk-native] init exception: %s: %s\n",
                    ex.name.UTF8String ?: "", ex.reason.UTF8String ?: "");
        }
    }
}

void mesh_native_run_loop(void) {
    @autoreleasepool {
        [NSApp run];
    }
}

void mesh_native_stop_loop(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp terminate:nil];
    });
}

void mesh_native_update_state(const char *state_json) {
    if (!state_json) return;
    NSString *copy = [NSString stringWithUTF8String:state_json];
    if (!copy) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        [gController applyStateJson:copy];
    });
}

void mesh_native_show_hud(const char *hud_json) {
    if (!hud_json) return;
    NSString *copy = [NSString stringWithUTF8String:hud_json];
    if (!copy) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        NSData *data = [copy dataUsingEncoding:NSUTF8StringEncoding];
        NSDictionary *payload = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
        if ([payload isKindOfClass:[NSDictionary class]]) {
            [gController showHudWithPayload:payload];
        }
    });
}

void mesh_native_show_mini(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [gController showMiniPanel];
    });
}

void mesh_native_hide_mini(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [gController hideMiniPanel];
    });
}

void mesh_native_toast(const char *message, int is_error) {
    if (!message) return;
    NSString *copy = [NSString stringWithUTF8String:message];
    if (!copy) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        [gController showToast:copy isError:(is_error != 0)];
    });
}
