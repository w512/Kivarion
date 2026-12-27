// Stands in for Kivarion in check-sparkle-macos.py, with the same bridge and framework.
#import <Sparkle/Sparkle.h>
#import "../macos/Sources/KivarionUpdater/updater.m"

static NSString *result;

// Only this temporary app accepts the local test update without a click.
@interface TestDriver : SPUStandardUserDriver
@end
@implementation TestDriver
- (void)showUpdateFoundWithAppcastItem:(SUAppcastItem *)item state:(SPUUserUpdateState *)state
    reply:(void (^)(SPUUserUpdateChoice))reply { reply(SPUUserUpdateChoiceInstall); }
- (void)showReadyToInstallAndRelaunch:(void (^)(SPUUserUpdateChoice))reply { reply(SPUUserUpdateChoiceInstall); }
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))acknowledge {
    NSLog(@"Install failed: %@", error);
    exit(7);
}
@end

@interface KivarionUpdater (Probe) <SPUUpdaterDelegate>
- (int)install:(BOOL)proceed;
- (void)look;
@end

@implementation KivarionUpdater (Probe)
- (int)install:(BOOL)proceed {
    NSBundle *bundle = NSBundle.mainBundle;
    __weak KivarionUpdater *bridge = self;
    requestQuit = ^{
        dispatch_async(dispatch_get_main_queue(), ^{
            [bridge finishQuit:proceed];
            // A refused update leaves the app running.
            if (!proceed) dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC),
                                         dispatch_get_main_queue(), ^{ puts("refused"); exit(0); });
        });
    };
    TestDriver *driver = [[TestDriver alloc] initWithHostBundle:bundle delegate:nil];
    SPUUpdater *updater = [[SPUUpdater alloc] initWithHostBundle:bundle applicationBundle:bundle
        userDriver:driver delegate:self];
    if (![updater startUpdater:NULL]) return 9;
    [updater checkForUpdates];
    [NSApp run];
    return 0;
}

- (void)look { [(SPUUpdater *)controller.updater checkForUpdateInformation]; }

- (void)updater:(SPUUpdater *)updater didFindValidUpdate:(SUAppcastItem *)item {
    result = [@"available:" stringByAppendingString:item.versionString];
}
- (void)updaterDidNotFindUpdate:(SPUUpdater *)updater error:(NSError *)error { result = @"current"; }
- (void)updater:(SPUUpdater *)updater didAbortWithError:(NSError *)error {
    if (!result) result = [NSString stringWithFormat:@"error:%ld", (long)error.code];
}
@end

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp finishLaunching];
        NSBundle *bundle = NSBundle.mainBundle;
        if (![bundle.bundleIdentifier hasPrefix:@"us.blokhin.kivarion.probe."]) return 1;
        if ([bundle objectForInfoDictionaryKey:@"ProbeInstalled"]) {
            NSURL *marker = [bundle.bundleURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:@"restarted"];
            return [@"ok" writeToURL:marker atomically:YES encoding:NSUTF8StringEncoding error:NULL] ? 0 : 8;
        }
        const char *install = getenv("KIVARION_TEST_INSTALL");
        if (install) {
            KivarionUpdater *bridge = [KivarionUpdater new];
            return [bridge install:strcmp(install, "yes") == 0];
        }
        KivarionUpdater *updater = [KivarionUpdater startWithQuit:^{}];
        if (!updater) return 2;
        [updater look];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:15];
        while (!result && deadline.timeIntervalSinceNow > 0) {
            [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
        }
        if (!result) return 6;
        puts(result.UTF8String);
        return 0;
    }
}
