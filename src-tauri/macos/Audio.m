#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#import <mach/mach.h>
#import <dlfcn.h>

bool dh_microphone_authorized(void) {
    @autoreleasepool {
        AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (status == AVAuthorizationStatusNotDetermined) {
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) { (void)granted; }];
        }
        return status == AVAuthorizationStatusAuthorized;
    }
}

void dh_sound(const void *bytes, size_t length) {
    NSData *data = [NSData dataWithBytes:bytes length:length];
    dispatch_async(dispatch_get_main_queue(), ^{
        static NSSound *sound;
        [sound stop];
        sound = [[NSSound alloc] initWithData:data];
        [sound play];
    });
}
uint64_t dh_available_memory(void) {
    vm_statistics64_data_t vm;
    mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
    mach_port_t host = mach_host_self();
    kern_return_t result = host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&vm, &count);
    mach_port_deallocate(mach_task_self(), host);
    return result == KERN_SUCCESS ? ((uint64_t)vm.free_count + vm.inactive_count) * vm_kernel_page_size : 0;
}

static bool readProperty(AudioObjectID obj, AudioObjectPropertySelector selector, void *value, UInt32 size);

// A full-duplex output device also has a microphone. Expose only its playback as an input.
OSStatus dh_open_output_tap(const char *outputUID, const char *aggregateUID, AudioObjectID *tap, AudioObjectID *device) {
    @autoreleasepool {
        CATapDescription *desc = [[CATapDescription alloc] initExcludingProcesses:@[]
            andDeviceUID:[NSString stringWithUTF8String:outputUID] withStream:0];
        desc.privateTap = YES;
        desc.muteBehavior = CATapUnmuted;
        desc.name = @"Dictation HUD echo reference";
        OSStatus status = AudioHardwareCreateProcessTap(desc, tap);
        if (status != noErr) return status;
        NSDictionary *properties = @{
            @kAudioAggregateDeviceNameKey: desc.name,
            @kAudioAggregateDeviceUIDKey: [NSString stringWithUTF8String:aggregateUID],
            @kAudioAggregateDeviceIsPrivateKey: @YES,
            @kAudioAggregateDeviceTapAutoStartKey: @YES,
            @kAudioAggregateDeviceTapListKey: @[@{@kAudioSubTapUIDKey: desc.UUID.UUIDString,
                                                   @kAudioSubTapDriftCompensationKey: @YES}]
        };
        status = AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)properties, device);
        if (status != noErr) AudioHardwareDestroyProcessTap(*tap);
        return status;
    }
}
// Meetings: everything the computer plays, from every process except this one, mixed to
// stereo. A global tap follows the audio whichever output device plays it.
OSStatus dh_open_system_tap(const char *aggregateUID, AudioObjectID *tap, AudioObjectID *device) {
    @autoreleasepool {
        NSMutableArray<NSNumber *> *excluded = [NSMutableArray array];
        AudioObjectPropertyAddress a = {kAudioHardwarePropertyTranslatePIDToProcessObject,
            kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
        pid_t pid = getpid();
        AudioObjectID own = kAudioObjectUnknown;
        UInt32 size = sizeof(own);
        if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, sizeof(pid), &pid, &size, &own) == noErr
            && own != kAudioObjectUnknown) {
            [excluded addObject:@(own)];
        }
        CATapDescription *desc = [[CATapDescription alloc] initStereoGlobalTapButExcludeProcesses:excluded];
        desc.privateTap = YES;
        desc.muteBehavior = CATapUnmuted;
        desc.name = @"Dictation HUD meeting audio";
        OSStatus status = AudioHardwareCreateProcessTap(desc, tap);
        if (status != noErr) return status;
        NSDictionary *properties = @{
            @kAudioAggregateDeviceNameKey: desc.name,
            @kAudioAggregateDeviceUIDKey: [NSString stringWithUTF8String:aggregateUID],
            @kAudioAggregateDeviceIsPrivateKey: @YES,
            @kAudioAggregateDeviceTapAutoStartKey: @YES,
            @kAudioAggregateDeviceTapListKey: @[@{@kAudioSubTapUIDKey: desc.UUID.UUIDString,
                                                   @kAudioSubTapDriftCompensationKey: @YES}]
        };
        status = AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)properties, device);
        if (status != noErr) AudioHardwareDestroyProcessTap(*tap);
        return status;
    }
}

// Whether any other process is playing sound right now. Used to tell a silent call apart from a
// tap that macOS keeps silent because System Audio Recording is not allowed.
bool dh_other_process_playing(void) {
    AudioObjectPropertyAddress a = {kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &a, 0, NULL, &size) != noErr || !size) return false;
    AudioObjectID *objects = malloc(size);
    if (!objects) return false;
    bool playing = false;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &size, objects) == noErr) {
        for (UInt32 i = 0; i < size / sizeof(*objects) && !playing; i++) {
            pid_t pid = 0;
            UInt32 output = 0;
            if (!readProperty(objects[i], kAudioProcessPropertyPID, &pid, sizeof(pid)) || pid <= 0 || pid == getpid()) continue;
            playing = readProperty(objects[i], kAudioProcessPropertyIsRunningOutput, &output, sizeof(output)) && output;
        }
    }
    free(objects);
    return playing;
}

// System Audio Recording has no public status API. The TCC preflight call answers 0 (allowed),
// 1 (denied) or 2 (not asked yet). It is looked up at run time; -1 when it is not available.
int dh_system_audio_permission(void) {
    static int (*preflight)(CFStringRef, CFDictionaryRef);
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        void *tcc = dlopen("/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC", RTLD_LAZY);
        if (tcc) preflight = dlsym(tcc, "TCCAccessPreflight");
    });
    if (!preflight) return -1;
    return preflight(CFSTR("kTCCServiceAudioCapture"), NULL);
}

// Asks once for System Audio Recording. The answer arrives later; callers read the status again.
void dh_request_system_audio_permission(void) {
    static void (*request)(CFStringRef, CFDictionaryRef, void (^)(BOOL));
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        void *tcc = dlopen("/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC", RTLD_LAZY);
        if (tcc) request = dlsym(tcc, "TCCAccessRequest");
    });
    if (request) request(CFSTR("kTCCServiceAudioCapture"), NULL, ^(BOOL granted) { (void)granted; });
}

// 0 allowed, 1 denied or restricted, 2 not asked yet.
int dh_microphone_permission(void) {
    switch ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio]) {
        case AVAuthorizationStatusAuthorized: return 0;
        case AVAuthorizationStatusNotDetermined: return 2;
        default: return 1;
    }
}

void dh_request_microphone_permission(void) {
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) { (void)granted; }];
}

void dh_close_output_tap(AudioObjectID tap, AudioObjectID device) {
    AudioHardwareDestroyAggregateDevice(device);
    AudioHardwareDestroyProcessTap(tap);
}

static dispatch_queue_t queue(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("com.r0ju.dictationhud.audio-mute", DISPATCH_QUEUE_SERIAL); });
    return q;
}
static AudioObjectID tap;
static NSSet<NSNumber *> *muted;
static dispatch_source_t timer;
static bool readProperty(AudioObjectID obj, AudioObjectPropertySelector selector, void *value, UInt32 size) {
    AudioObjectPropertyAddress a = {selector, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    return AudioObjectGetPropertyData(obj, &a, 0, NULL, &size, value) == noErr;
}
static void clearTap(void) {
    if (tap) AudioHardwareDestroyProcessTap(tap);
    tap = 0;
    muted = nil;
}
// Resolve helper processes (including browser audio services) to their outer app bundle.
static NSString *owner(pid_t pid, AudioObjectID object) {
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    NSURL *url = app.bundleURL;
    NSArray *parts = url.path.pathComponents;
    for (NSUInteger i = 0; i < parts.count; i++) {
        if ([parts[i] hasSuffix:@".app"]) {
            NSString *path = [NSString pathWithComponents:[parts subarrayWithRange:NSMakeRange(0, i+1)]];
            NSString *bundle = [NSBundle bundleWithPath:path].bundleIdentifier;
            if (bundle) return bundle.lowercaseString;
        }
    }
    CFStringRef value = NULL;
    readProperty(object, kAudioProcessPropertyBundleID, &value, sizeof(value));
    return [CFBridgingRelease(value) lowercaseString];
}
static bool meeting(NSString *bundle) {
    for (NSString *part in @[@"zoom", @"teams", @"facetime", @"discord", @"slack", @"skype", @"webex",
            @"whatsapp", @"telegram", @"signal", @"viber", @"ringcentral", @"gotomeeting", @"chime", @"messenger",
            @"bluejeans", @"wechat", @"dialpad", @"aircall", @"element", @"wire", @"weixin", @"zalo"]) {
        if ([bundle containsString:part]) return true;
    }
    return false;
}
static void refreshMute(void) {
    AudioObjectPropertyAddress a = {kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &a, 0, NULL, &size) != noErr) { clearTap(); return; }
    NSMutableData *buffer = [NSMutableData dataWithLength:size];
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &size, buffer.mutableBytes) != noErr) { clearTap(); return; }
    const AudioObjectID *objects = buffer.bytes;
    NSMutableDictionary *outputs = [NSMutableDictionary dictionary];
    NSMutableSet *inputs = [NSMutableSet set];
    for (UInt32 i = 0; i < size / sizeof(*objects); i++) {
        AudioObjectID obj = objects[i];
        pid_t pid = 0;
        UInt32 input = 0, output = 0;
        if (!readProperty(obj, kAudioProcessPropertyPID, &pid, sizeof(pid)) || pid <= 0 || pid == getpid()) continue;
        NSString *bundle = owner(pid, obj);
        if (!bundle.length || meeting(bundle) || [bundle isEqual:@"com.apple.systemuiserver"] || [bundle isEqual:@"com.apple.audio.coreaudiod"]) continue;
        if (!readProperty(obj, kAudioProcessPropertyIsRunningInput, &input, sizeof(input)) || input) [inputs addObject:bundle];
        if (readProperty(obj, kAudioProcessPropertyIsRunningOutput, &output, sizeof(output)) && output) outputs[@(obj)] = bundle;
    }
    NSMutableSet *desired = [NSMutableSet set];
    for (NSNumber *obj in outputs) if (![inputs containsObject:outputs[obj]]) [desired addObject:obj];
    if ([desired isEqual:muted]) return;
    clearTap();
    if (!desired.count) return;
    CATapDescription *desc = [[CATapDescription alloc] initStereoMixdownOfProcesses:desired.allObjects];
    desc.privateTap = YES;
    desc.name = @"Dictation HUD recording mute";
    desc.muteBehavior = CATapMuted;
    if (AudioHardwareCreateProcessTap(desc, &tap) == noErr) muted = [desired copy];
}
void dh_mute(bool enabled, bool wait) {
    dispatch_block_t change = ^{
        if (!enabled) {
            if (timer) dispatch_source_cancel(timer);
            timer = nil; clearTap(); return;
        }
        if (timer) return;
        timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, queue());
        dispatch_source_set_timer(timer, DISPATCH_TIME_NOW, NSEC_PER_SEC, 100 * NSEC_PER_MSEC);
        dispatch_source_set_event_handler(timer, ^{ @autoreleasepool { refreshMute(); } });
        dispatch_resume(timer);
    };
    if (wait) dispatch_sync(queue(), change); else dispatch_async(queue(), change);
}
void dh_place(void *ptr, bool anchored, int x, int y, int edge, double banner, double length, double thickness, double gap) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    NSArray<NSScreen *> *screens = NSScreen.screens;
    NSPoint point = anchored ? NSMakePoint(x, NSMaxY(screens.firstObject.frame) - y) : NSEvent.mouseLocation;
    NSScreen *screen = screens.firstObject;
    for (NSScreen *candidate in screens) if (NSPointInRect(point, candidate.frame)) { screen = candidate; break; }
    if (!screen) return;
    NSRect work = screen.visibleFrame;
    BOOL vertical = !banner && (edge == 1 || edge == 3);
    CGFloat w = banner ? MIN(banner, work.size.width - 2*gap) : (vertical ? thickness : length);
    CGFloat h = vertical ? length : thickness;
    CGFloat left = NSMidX(work) - w/2, bottom = NSMidY(work) - h/2;
    switch (edge) {
        case 0: bottom = NSMaxY(work) - h - gap; break;
        case 1: left = NSMaxX(work) - w - gap; break;
        case 2: bottom = NSMinY(work) + gap; break;
        case 3: left = NSMinX(work) + gap; break;
    }
    [window setFrame:NSMakeRect(round(left), round(bottom), w, h) display:YES];
    window.collectionBehavior |= NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
    window.level = NSStatusWindowLevel;
    [window orderFrontRegardless];
}

// WebKit delivers DOM events across processes. By the time the toolbar asks AppKit
// to drag, NSApp.currentEvent can already be an unrelated event.
static NSEvent *toolbarMouseDown;

void dh_track_toolbar_clicks(void *ptr) {
    __weak NSWindow *window = (__bridge NSWindow *)ptr;
    [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp
                                          handler:^NSEvent *(NSEvent *event) {
        toolbarMouseDown = event.type == NSEventTypeLeftMouseDown && event.window == window ? event : nil;
        return event;
    }];
}

void dh_drag_main_toolbar(void *ptr) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    NSEvent *event = toolbarMouseDown;
    toolbarMouseDown = nil;
    if (event && event.window == window) {
        [window performWindowDragWithEvent:event];
    }
}
