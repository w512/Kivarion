#import "include/updater.h"
#import <AppKit/AppKit.h>

// The parts of Sparkle used here. The class is looked up after loading.
@protocol KivarionSparkleUpdater
- (BOOL)startUpdater:(NSError **)error;
- (void)checkForUpdates;
@property BOOL automaticallyChecksForUpdates;
@end

@protocol KivarionSparkleController
- (instancetype)initWithStartingUpdater:(BOOL)start updaterDelegate:(id)delegate userDriverDelegate:(id)driver;
@property (readonly) id<KivarionSparkleUpdater> updater;
@end

@implementation KivarionUpdater {
    id<KivarionSparkleController> controller;
    void (^requestQuit)(void);
    void (^resumeInstall)(void);
    BOOL cancelled;
}

+ (BOOL)loadSparkle {
    NSBundle *bundle = NSBundle.mainBundle;
    if (![bundle.bundleURL.pathExtension isEqualToString:@"app"] ||
        ![bundle objectForInfoDictionaryKey:@"SUFeedURL"]) return NO;
    NSURL *url = [bundle.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
    NSError *error = nil;
    if (![[NSBundle bundleWithURL:url] loadAndReturnError:&error]) {
        NSLog(@"Cannot load Sparkle: %@", error);
        return NO;
    }
    return YES;
}

+ (instancetype)startWithQuit:(void (^)(void))quit {
    if (![self loadSparkle]) return nil;
    NSError *error = nil;
    KivarionUpdater *updater = [self new];
    updater->requestQuit = [quit copy];
    Class cls = NSClassFromString(@"SPUStandardUpdaterController");
    updater->controller = [(id<KivarionSparkleController>)[cls alloc] initWithStartingUpdater:NO
        updaterDelegate:updater userDriverDelegate:nil];
    if (![updater->controller.updater startUpdater:&error]) {
        NSLog(@"Cannot start Sparkle: %@", error);
        return nil;
    }
    return updater;
}

- (void)check { [controller.updater checkForUpdates]; }
- (BOOL)automatic { return controller.updater.automaticallyChecksForUpdates; }
- (void)setAutomatic:(BOOL)automatic { controller.updater.automaticallyChecksForUpdates = automatic; }

- (void)finishQuit:(BOOL)proceed {
    if (!resumeInstall) return;
    void (^resume)(void) = resumeInstall;
    resumeInstall = nil;
    // Sparkle asks updaterShouldRelaunchApplication again when it goes on.
    cancelled = !proceed;
    resume();
    cancelled = NO;
}

// MARK: SPUUpdaterDelegate

- (BOOL)updaterShouldRelaunchApplication:(id)updater { return !cancelled; }

- (BOOL)updater:(id)updater shouldPostponeRelaunchForUpdate:(id)item
    untilInvokingBlock:(void (^)(void))resume {
    resumeInstall = [resume copy];
    requestQuit();
    return YES;
}

@end
