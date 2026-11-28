#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>

// Keep Sparkle's own verification and installation, and drive the existing React update controls.
typedef void (*UpdateEvent)(const char *, const char *, int);
@interface HUDUpdateDriver : NSObject <SPUUserDriver>
@property(copy) void (^choice)(SPUUserUpdateChoice);
@property(nonatomic) UpdateEvent event;
@property uint64_t received, expected;
@end

@implementation HUDUpdateDriver
- (void)showUpdatePermissionRequest:(SPUUpdatePermissionRequest *)request reply:(void (^)(SUUpdatePermissionResponse *))reply {
    reply([[NSClassFromString(@"SUUpdatePermissionResponse") alloc] initWithAutomaticUpdateChecks:NO sendSystemProfile:NO]);
}
- (void)showUserInitiatedUpdateCheckWithCancellation:(void (^)(void))cancellation {}
- (void)showUpdateFoundWithAppcastItem:(SUAppcastItem *)item state:(SPUUserUpdateState *)state reply:(void (^)(SPUUserUpdateChoice))reply {
    self.choice = reply;
    self.event("available", item.displayVersionString.UTF8String, 0);
}
- (void)showUpdateReleaseNotesWithDownloadData:(SPUDownloadData *)data {}
- (void)showUpdateReleaseNotesFailedToDownloadWithError:(NSError *)error {}
- (void)showUpdateNotFoundWithError:(NSError *)error acknowledgement:(void (^)(void))ack {
    self.event("uptodate", NULL, 0); ack();
}
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))ack {
    self.event("error", error.localizedDescription.UTF8String, 0); ack();
}
- (void)showDownloadInitiatedWithCancellation:(void (^)(void))cancel {
    self.received = self.expected = 0; self.event("downloading", NULL, 0);
}
- (void)showDownloadDidReceiveExpectedContentLength:(uint64_t)length { self.expected = length; }
- (void)showDownloadDidReceiveDataOfLength:(uint64_t)length {
    self.received += length; self.event("downloading", NULL, self.expected ? MIN(100, self.received * 100 / self.expected) : 0);
}
- (void)showDownloadDidStartExtractingUpdate { self.event("downloading", NULL, 100); }
- (void)showExtractionReceivedProgress:(double)progress {}
- (void)showReadyToInstallAndRelaunch:(void (^)(SPUUserUpdateChoice))reply {
    self.event("ready", NULL, 0); reply(SPUUserUpdateChoiceInstall);
}
- (void)showInstallingUpdateWithApplicationTerminated:(BOOL)terminated retryTerminatingApplication:(void (^)(void))retry {}
- (void)showUpdateInstalledAndRelaunched:(BOOL)relaunched acknowledgement:(void (^)(void))ack { ack(); }
- (void)dismissUpdateInstallation { self.choice = nil; }
@end

void dh_update(bool install, UpdateEvent event) {
    static HUDUpdateDriver *driver;
    static SPUUpdater *updater;
    if (!updater) {
        NSBundle *app = NSBundle.mainBundle;
        NSURL *url = [app.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
        NSError *error = nil;
        if (!url || ![[NSBundle bundleWithURL:url] loadAndReturnError:&error]) {
            event("error", "Open the installed Dictation HUD app to check for updates.", 0); return;
        }
        driver = [HUDUpdateDriver new]; driver.event = event;
        updater = [[NSClassFromString(@"SPUUpdater") alloc] initWithHostBundle:app applicationBundle:app userDriver:driver delegate:nil];
        if (![updater startUpdater:&error]) {
            updater = nil; event("error", error.localizedDescription.UTF8String, 0); return;
        }
    }
    if (driver.choice) {
        if (install) {
            void (^reply)(SPUUserUpdateChoice) = driver.choice;
            driver.choice = nil;
            reply(SPUUserUpdateChoiceInstall);
        }
    } else if (!install && updater.canCheckForUpdates) {
        [updater checkForUpdates];
    } else {
        event("error", "An update operation is already running.", 0);
    }
}
