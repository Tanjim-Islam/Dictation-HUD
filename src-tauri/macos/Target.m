#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>

// Opaque, process-local identities. AX elements from separate queries compare by CFEqual.
// Retaining only recently used elements bounds memory even in long-running sessions.
static NSMutableDictionary<NSNumber *, id> *elements;
static NSUInteger sequence;
static NSNumber *identity(id element) {
    if (!element) return @0;
    @synchronized (NSWorkspace.class) {
        if (!elements) elements = [NSMutableDictionary dictionary];
        for (NSNumber *key in elements)
            if (CFEqual((__bridge CFTypeRef)elements[key], (__bridge CFTypeRef)element)) return key;
        NSNumber *key = @(++sequence);
        elements[key] = element;
        if (sequence > 128) [elements removeObjectForKey:@(sequence - 128)];
        return key;
    }
}
static id lookup(NSInteger token) {
    @synchronized (NSWorkspace.class) { return elements[@(token)]; }
}
static id attr(id element, CFStringRef key) {
    if (!element) return nil;
    CFTypeRef value = NULL;
    AXUIElementCopyAttributeValue((__bridge AXUIElementRef)element, key, &value);
    return CFBridgingRelease(value);
}
static NSString *stringAttr(id element, CFStringRef key) {
    id v = attr(element, key);
    return [v isKindOfClass:NSString.class] ? v : @"";
}
static id appElement(pid_t pid) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, 0.25);
    return CFBridgingRelease(app);
}
static NSRunningApplication *front(void) { return NSWorkspace.sharedWorkspace.frontmostApplication; }
static id pasteField(id app) {
    id field = attr(app, kAXFocusedUIElementAttribute);
    NSString *role = stringAttr(field, kAXRoleAttribute);
    if (!role.length) return nil;
    // A web view or pane can stay focused while the actual text field changes.
    if ([@[@"AXApplication", @"AXWindow", @"AXSheet", @"AXWebArea", @"AXGroup",
           @"AXScrollArea", @"AXSplitGroup"] containsObject:role] &&
        ![attr(field, CFSTR("AXEditable")) boolValue] && !attr(field, kAXSelectedTextRangeAttribute)) return nil;
    return field;
}
static id frontWindow(void) {
    NSRunningApplication *app = front();
    return app ? attr(appElement(app.processIdentifier), kAXFocusedWindowAttribute) : nil;
}
static char *json(id object) {
    NSData *data = object ? [NSJSONSerialization dataWithJSONObject:object options:NSJSONWritingFragmentsAllowed error:nil] : nil;
    NSString *s = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
    return s ? strdup(s.UTF8String) : NULL;
}
void dh_request_access(void) {
    if (!AXIsProcessTrusted()) AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)@{(__bridge NSString *)kAXTrustedCheckOptionPrompt:@YES});
}
bool dh_has_access(void) {
    return AXIsProcessTrusted();
}
static NSDictionary *describe(NSRunningApplication *app) {
    if (!app || !AXIsProcessTrusted()) return nil;
    id window = attr(appElement(app.processIdentifier), kAXFocusedWindowAttribute);
    if (!window) return nil;
    NSString *bundle = app.bundleIdentifier;
    NSString *kind = app.processIdentifier == getpid() ? @"own_app" :
        ([@[@"com.apple.dock", @"com.apple.systemuiserver", @"com.apple.controlcenter"] containsObject:bundle ?: @""] ? @"shell" : @"app");
    id field = pasteField(appElement(app.processIdentifier));
    return @{@"hwnd":identity(window), @"pid":@(app.processIdentifier), @"title":stringAttr(window, kAXTitleAttribute),
             @"process":app.localizedName ?: @"", @"class_name":bundle ?: @"", @"kind":kind,
             @"thread_id":@0, @"focus_hwnd":identity(field), @"elevated_mismatch":@NO};
}
char *dh_target(void) { @autoreleasepool { return json(describe(front())); } }
static NSDictionary *last;
static void remember(NSRunningApplication *app) {
    NSDictionary *t = describe(app);
    if ([t[@"kind"] isEqual:@"app"]) @synchronized (NSWorkspace.class) { last = t; }
}
void dh_track(void) {
    remember(front());
    [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceDidDeactivateApplicationNotification
        object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *n) {
            // Capture the last document even if several windows were used within the same app.
            remember(n.userInfo[NSWorkspaceApplicationKey]);
        }];
    [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceDidActivateApplicationNotification
        object:nil queue:NSOperationQueue.mainQueue usingBlock:^(__unused NSNotification *n) { remember(front()); }];
}
char *dh_last(void) {
    @autoreleasepool {
        remember(front());
        NSDictionary *saved;
        @synchronized (NSWorkspace.class) { saved = last; }
        id window = attr(appElement([saved[@"pid"] intValue]), kAXFocusedWindowAttribute);
        return saved && [window isEqual:lookup([saved[@"hwnd"] integerValue])] ? json(saved) : NULL;
    }
}
bool dh_valid(NSInteger token, pid_t pid) {
    @autoreleasepool {
        id element = lookup(token);
        // Reading the role verifies the remote window is still alive.
        pid_t owner = 0;
        return element && AXUIElementGetPid((__bridge AXUIElementRef)element, &owner) == kAXErrorSuccess &&
            owner == pid && [attr(element, kAXRoleAttribute) isEqual:@"AXWindow"];
    }
}
bool dh_activate(NSInteger token, pid_t pid) {
    @autoreleasepool {
        id window = lookup(token);
        if (!window || !dh_valid(token, pid)) return false;
        if ([window isEqual:frontWindow()]) return true;
        if (front().processIdentifier != getpid()) return false;
        NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (![app activateWithOptions:0]) return false;
        AXUIElementPerformAction((__bridge AXUIElementRef)window, kAXRaiseAction);
        for (int i = 0; i < 15; i++) {
            if ([window isEqual:frontWindow()]) return true;
            [NSThread sleepForTimeInterval:0.02];
        }
        return false;
    }
}
bool dh_center(NSInteger token, double *x, double *y) {
    @autoreleasepool {
        id window = lookup(token);
        id pos = attr(window, kAXPositionAttribute), size = attr(window, kAXSizeAttribute);
        CGPoint p; CGSize s;
        if (!pos || !size || !AXValueGetValue((__bridge AXValueRef)pos, kAXValueCGPointType, &p) ||
            !AXValueGetValue((__bridge AXValueRef)size, kAXValueCGSizeType, &s)) return false;
        *x = p.x + s.width / 2; *y = p.y + s.height / 2;
        return true;
    }
}
// AX tab groups in AppKit, Safari and Chromium can contain several nested containers.
// Avoid web page content and cap the search so remote AX calls stay bounded.
static NSDictionary *tab(id element, int depth, int *budget) {
    if (!element || !*budget || depth > 7) return nil;
    --*budget;
    NSString *role = stringAttr(element, kAXRoleAttribute);
    if ([role isEqual:@"AXWebArea"] || [role isEqual:@"AXTextArea"]) return nil;
    NSArray *tabs = attr(element, CFSTR("AXTabs"));
    if (!tabs && [role isEqual:@"AXTabGroup"]) tabs = attr(element, kAXChildrenAttribute);
    for (NSUInteger i = 0; i < tabs.count; i++) {
        id item = tabs[i];
        if ([attr(item, kAXSelectedAttribute) isEqual:@YES] || [attr(item, kAXValueAttribute) isEqual:@1])
            return @{@"index":@(i), @"count":@(tabs.count), @"id":@[identity(item)]};
    }
    for (id child in attr(element, kAXChildrenAttribute)) {
        if (!*budget) break;
        NSDictionary *found = tab(child, depth + 1, budget);
        if (found) return found;
    }
    return nil;
}
static NSDictionary *selectedTab(id window) {
    int budget = 70;
    NSDictionary *selected = tab(window, 0, &budget);
    if (selected) return selected;
    // Some editors expose a selected document or its title instead of an AX tab group.
    NSString *document = stringAttr(window, kAXDocumentAttribute);
    if (!document.length) document = stringAttr(window, kAXTitleAttribute);
    return document.length ? @{@"index":@0, @"count":@1, @"id":@[identity(document)]} : nil;
}
char *dh_tab(NSInteger token) { @autoreleasepool { return json(selectedTab(lookup(token))); } }
static id focused(void) {
    NSRunningApplication *app = front();
    return app ? attr(appElement(app.processIdentifier), kAXFocusedUIElementAttribute) : nil;
}
static bool secure(id field) {
    if (!field || !attr(field, kAXRoleAttribute)) return true;
    for (NSString *key in @[@"AXSubrole", @"AXIdentifier", @"AXDescription", @"AXTitle", @"AXPlaceholderValue"]) {
        NSString *hint = stringAttr(field, (__bridge CFStringRef)key);
        if ([hint rangeOfString:@"secure|password|passwd|passcode|one.?time|security code|credential|secret|pincode|\\b(pin|otp|cvv|cvc|ssn)\\b"
                        options:NSRegularExpressionSearch | NSCaseInsensitiveSearch].location != NSNotFound) return true;
    }
    return false;
}
char *dh_focus(NSInteger token) {
    @autoreleasepool {
        id field = focused();
        if (!field || ![frontWindow() isEqual:lookup(token)]) return NULL;
        return json(@{@"runtime_id":@[identity(field)], @"secure":@(secure(field)), @"tab":selectedTab(lookup(token)) ?: NSNull.null});
    }
}
static NSString *textRange(id field, CFRange range) {
    if (range.length == 0) return @"";
    id param = CFBridgingRelease(AXValueCreate(kAXValueCFRangeType, &range));
    CFTypeRef value = NULL;
    AXUIElementCopyParameterizedAttributeValue((__bridge AXUIElementRef)field, kAXStringForRangeParameterizedAttribute,
                                                (__bridge CFTypeRef)param, &value);
    id text = CFBridgingRelease(value);
    return [text isKindOfClass:NSString.class] && [text length] == (NSUInteger)range.length ? text : nil;
}
bool dh_cursor_matches(NSInteger fieldToken) {
    @autoreleasepool {
        id field = focused();
        return [field isEqual:lookup(fieldToken)] && !secure(field);
    }
}
char *dh_cursor(NSInteger windowToken, NSInteger fieldToken) {
    @autoreleasepool {
        id field = lookup(fieldToken);
        if (![frontWindow() isEqual:lookup(windowToken)] || !dh_cursor_matches(fieldToken)) return NULL;
        id length = attr(field, kAXNumberOfCharactersAttribute);
        id selected = attr(field, kAXSelectedTextRangeAttribute);
        CFRange range;
        if (![length isKindOfClass:NSNumber.class] || !selected || CFGetTypeID((__bridge CFTypeRef)selected) != AXValueGetTypeID() ||
            !AXValueGetValue((__bridge AXValueRef)selected, kAXValueCFRangeType, &range)) return NULL;
        NSInteger count = [length integerValue];
        if (range.location < 0 || range.location > count || range.length < 0 || range.length > count - range.location) return NULL;
        CFIndex end = range.location + range.length;
        CFIndex left = MIN(range.location, 64), right = MIN(count - end, 64);
        NSString *before = textRange(field, CFRangeMake(range.location - left, left));
        NSString *after = textRange(field, CFRangeMake(end, right));
        if (!before || !after || ![frontWindow() isEqual:lookup(windowToken)] || !dh_cursor_matches(fieldToken) ||
            ![selected isEqual:attr(field, kAXSelectedTextRangeAttribute)]) return NULL;
        // AX ranges use UTF-16 units. Leave a split character outside the context window.
        if (before.length && CFStringIsSurrogateLowCharacter([before characterAtIndex:0])) before = [before substringFromIndex:1];
        if (after.length && CFStringIsSurrogateHighCharacter([after characterAtIndex:after.length - 1])) after = [after substringToIndex:after.length - 1];
        return json(@{@"before":before, @"after":after, @"focus_id":@[@(fieldToken)]});
    }
}
char *dh_text(size_t limit, bool beforeCaret, NSInteger windowToken, NSInteger fieldToken) {
    @autoreleasepool {
        id field = focused();
        if (secure(field)) return NULL;
        if (beforeCaret && (![field isEqual:lookup(fieldToken)] || ![frontWindow() isEqual:lookup(windowToken)])) return NULL;
        NSString *text;
        if (beforeCaret) {
            id selected = attr(field, kAXSelectedTextRangeAttribute);
            CFRange caret;
            if (!selected || !AXValueGetValue((__bridge AXValueRef)selected, kAXValueCFRangeType, &caret) || caret.location < 0) return NULL;
            CFIndex n = MIN(caret.location, (CFIndex)limit);
            CFRange range = CFRangeMake(caret.location - n, n);
            text = textRange(field, range);
        } else {
            text = attr(field, kAXValueAttribute);
        }
        if (![text isKindOfClass:NSString.class] || text.length > limit || ![focused() isEqual:field]) return NULL;
        if (beforeCaret && ![frontWindow() isEqual:lookup(windowToken)]) return NULL;
        return json(@[@[identity(field)], text]);
    }
}
bool dh_modifiers(void) {
    CGEventFlags mask = kCGEventFlagMaskCommand | kCGEventFlagMaskAlternate | kCGEventFlagMaskControl | kCGEventFlagMaskShift;
    return (CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & mask) != 0;
}
bool dh_paste(NSInteger token, NSInteger fieldToken) {
    @autoreleasepool {
        if (!AXIsProcessTrusted() || dh_modifiers() || ![frontWindow() isEqual:lookup(token)]) return false;
        if (!fieldToken || ![focused() isEqual:lookup(fieldToken)]) return false;
        CGEventRef down = CGEventCreateKeyboardEvent(NULL, 9, true), up = CGEventCreateKeyboardEvent(NULL, 9, false);
        if (down && up) {
            CGEventSetFlags(down, kCGEventFlagMaskCommand);
            // Command belongs to the synthetic key-down. Leaving it on key-up makes the
            // session report Command held until the next physical event, blocking another paste.
            CGEventSetFlags(up, 0);
            CGEventPost(kCGHIDEventTap, down); CGEventPost(kCGHIDEventTap, up);
        }
        if (down) CFRelease(down);
        if (up) CFRelease(up);
        return down && up;
    }
}
