#define _DARWIN_C_SOURCE
#import <AppKit/AppKit.h>
#include "window.h"

@interface PearClipView : NSClipView
@end
@implementation PearClipView
- (BOOL)isFlipped { return YES; }
@end

@interface PearWindowDelegate : NSObject <NSWindowDelegate, NSTextFieldDelegate>
@property(nonatomic, assign) PearWindow *owner;
@property(nonatomic, strong) NSWindow *window;
@end

@implementation PearWindowDelegate
- (void)windowWillClose:(NSNotification *)notification {
    if (_owner) _owner->closed = 1;
}
- (void)changed:(NSControl *)sender {
    if (!_owner || sender.tag <= 0 || (size_t)sender.tag >= _owner->count) return;
    PearControl *c = _owner->controls[sender.tag];
    switch (c->kind) {
        case UI_TEXT: pear_window_emit(c, sender.stringValue.UTF8String, 0); break;
        case UI_CHECK: pear_window_emit(c, "", [(NSButton *)sender state] == NSControlStateValueOn); break;
        case UI_SLIDER: pear_window_emit(c, "", sender.intValue); break;
        case UI_DROPDOWN: {
            NSInteger index = [(NSPopUpButton *)sender indexOfSelectedItem];
            if (index >= 0) pear_window_emit(c, "", (int)index);
            break;
        }
        default: pear_window_emit(c, "", 0);
    }
}
- (void)controlTextDidChange:(NSNotification *)notification {
    [self changed:notification.object];
}
@end

static NSStackView *stack(BOOL horizontal, int gap, int padding) {
    NSStackView *view = [NSStackView stackViewWithViews:@[]];
    view.orientation = horizontal ? NSUserInterfaceLayoutOrientationHorizontal : NSUserInterfaceLayoutOrientationVertical;
    view.alignment = horizontal ? NSLayoutAttributeCenterY : NSLayoutAttributeLeading;
    view.spacing = gap;
    view.edgeInsets = NSEdgeInsetsMake(padding, padding, padding, padding);
    return view;
}

int pear_window_open(PearWindow *w, const char *title, int width, int height) {
    @autoreleasepool {
        if (![NSThread isMainThread]) return 0;
        [NSApplication sharedApplication];
        if (![NSScreen mainScreen]) return 0;
        static BOOL launched;
        if (!launched) {
            [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
            [NSApp finishLaunching];
            launched = YES;
        }
        PearWindowDelegate *delegate = [PearWindowDelegate new];
        delegate.owner = w;
        delegate.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, width, height)
            styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable |
                      NSWindowStyleMaskMiniaturizable backing:NSBackingStoreBuffered defer:NO];
        delegate.window.releasedWhenClosed = NO;
        delegate.window.delegate = delegate;
        delegate.window.title = [NSString stringWithUTF8String:title];
        NSStackView *root = stack(NO, 0, 0);
        delegate.window.contentView = root;
        [delegate.window center];
        w->controls[0]->widget = (__bridge void *)root;
        w->native = (__bridge_retained void *)delegate;
        return 1;
    }
}

void pear_window_add(PearControl *parent, PearControl *c, const char *text, const char **items) {
    @autoreleasepool {
        PearWindowDelegate *delegate = (__bridge PearWindowDelegate *)c->window->native;
        NSString *title = [NSString stringWithUTF8String:text];
        NSView *view = nil;
        switch (c->kind) {
            case UI_COLUMN:
            case UI_ROW:
                view = stack(c->kind == UI_ROW, c->first, c->second);
                break;
            case UI_GRID: {
                NSGridView *grid = [NSGridView gridViewWithNumberOfColumns:c->value rows:0];
                grid.rowSpacing = grid.columnSpacing = c->first;
                NSStackView *box = stack(NO, 0, c->second);
                [box addArrangedSubview:grid];
                c->widget = (__bridge void *)grid;
                view = box;
                break;
            }
            case UI_SCROLL: {
                NSScrollView *scroll = [NSScrollView new];
                scroll.contentView = [PearClipView new];
                scroll.hasVerticalScroller = YES;
                scroll.hasHorizontalScroller = YES;
                scroll.autohidesScrollers = YES;
                [scroll.heightAnchor constraintGreaterThanOrEqualToConstant:100].active = YES;
                [scroll.widthAnchor constraintGreaterThanOrEqualToConstant:160].active = YES;
                view = scroll;
                break;
            }
            case UI_LABEL: view = [NSTextField labelWithString:title]; break;
            case UI_BUTTON: view = [NSButton buttonWithTitle:title target:delegate action:@selector(changed:)]; break;
            case UI_TEXT: {
                NSTextField *field = [NSTextField textFieldWithString:title];
                field.delegate = delegate;
                [field.widthAnchor constraintGreaterThanOrEqualToConstant:140].active = YES;
                view = field;
                break;
            }
            case UI_CHECK: {
                NSButton *button = [NSButton checkboxWithTitle:title target:delegate action:@selector(changed:)];
                button.state = c->value ? NSControlStateValueOn : NSControlStateValueOff;
                view = button;
                break;
            }
            case UI_SLIDER: {
                NSSlider *slider = [NSSlider sliderWithValue:c->value minValue:c->first maxValue:c->second
                                                     target:delegate action:@selector(changed:)];
                [slider.widthAnchor constraintGreaterThanOrEqualToConstant:140].active = YES;
                view = slider;
                break;
            }
            case UI_DROPDOWN: {
                NSPopUpButton *menu = [[NSPopUpButton alloc] initWithFrame:NSZeroRect pullsDown:NO];
                for (int i = 0; i < c->first; i++) {
                    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:[NSString stringWithUTF8String:items[i]]
                                                                  action:NULL keyEquivalent:@""];
                    [menu.menu addItem:item];
                }
                [menu selectItemAtIndex:c->value];
                menu.target = delegate;
                menu.action = @selector(changed:);
                view = menu;
                break;
            }
        }
        if (c->kind >= UI_LABEL) [(NSControl *)view setTag:c->id];
        if (!c->widget) c->widget = (__bridge void *)view;
        view.translatesAutoresizingMaskIntoConstraints = NO;
        NSView *container = (__bridge NSView *)parent->widget;
        if (parent->kind == UI_GRID) {
            NSGridView *grid = (NSGridView *)container;
            NSInteger column = parent->children % parent->value;
            if (!column) [grid addRowWithViews:@[view]];
            else [grid cellAtColumnIndex:column rowIndex:grid.numberOfRows - 1].contentView = view;
        } else if (parent->kind == UI_SCROLL) {
            NSScrollView *scroll = (NSScrollView *)container;
            scroll.documentView = view;
            [view.leadingAnchor constraintEqualToAnchor:scroll.contentView.leadingAnchor].active = YES;
            [view.topAnchor constraintEqualToAnchor:scroll.contentView.topAnchor].active = YES;
        } else {
            [(NSStackView *)container addArrangedSubview:view];
            if (c->kind == UI_SCROLL && parent->kind == UI_COLUMN)
                [view.trailingAnchor constraintEqualToAnchor:container.trailingAnchor constant:-parent->second].active = YES;
        }
    }
}

void pear_window_set_text(PearControl *c, const char *text) {
    @autoreleasepool {
        NSControl *control = (__bridge NSControl *)c->widget;
        NSString *value = [NSString stringWithUTF8String:text];
        if ([control isKindOfClass:[NSButton class]]) [(NSButton *)control setTitle:value];
        else control.stringValue = value;
    }
}

void pear_window_set_value(PearControl *c, int value) {
    @autoreleasepool {
        NSControl *control = (__bridge NSControl *)c->widget;
        if (c->kind == UI_DROPDOWN) [(NSPopUpButton *)control selectItemAtIndex:value];
        else control.intValue = value;
    }
}

void pear_window_wait(PearWindow *w) {
    @autoreleasepool {
        PearWindowDelegate *delegate = (__bridge PearWindowDelegate *)w->native;
        if (!delegate.window.visible) {
            [delegate.window makeKeyAndOrderFront:nil];
            if (@available(macOS 14.0, *)) [NSApp activate];
            else [NSApp activateIgnoringOtherApps:YES];
        }
    }
    while (!w->closed && !w->head && !w->failed) {
        @autoreleasepool {
            NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantFuture]
                                                    inMode:NSDefaultRunLoopMode dequeue:YES];
            if (event) [NSApp sendEvent:event];
            [NSApp updateWindows];
        }
    }
}

void pear_window_destroy(PearWindow *w) {
    @autoreleasepool {
        PearWindowDelegate *delegate = (__bridge_transfer PearWindowDelegate *)w->native;
        delegate.owner = NULL;
        delegate.window.delegate = nil;
        [delegate.window close];
    }
}
