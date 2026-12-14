// AppKit asks the app delegate before Quit in the app menu, Command-Q, logging out or a quit
// Apple event. The delegate (tao's) does not answer, so one is added: "later" gives the app time
// to close a recording, and dh_quit_finish then lets AppKit quit as it would have.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>

typedef void (*dh_quit_requested)(void);

static dh_quit_requested requested;
static BOOL closing;

static NSApplicationTerminateReply shouldTerminate(id self, SEL _cmd, NSApplication *sender) {
  (void)self;
  (void)_cmd;
  (void)sender;
  if (!requested) return NSTerminateNow;
  if (!closing) {
    closing = YES;
    requested();
  }
  return NSTerminateLater;
}

void dh_quit_install(dh_quit_requested callback) {
  requested = callback;
  id delegate = NSApp.delegate;
  if (!delegate) return;
  Class cls = object_getClass(delegate);
  SEL sel = @selector(applicationShouldTerminate:);
  if (!class_getInstanceMethod(cls, sel)) {
    class_addMethod(cls, sel, (IMP)shouldTerminate, "Q@:@");
  }
}

void dh_quit_finish(void) {
  dispatch_async(dispatch_get_main_queue(), ^{
    [NSApp replyToApplicationShouldTerminate:YES];
  });
}
