#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

/// The update service of the packaged app. Sparkle is only in the app bundle:
/// it is loaded at run time, so tests and `swift run` work without it.
/// Everything here is called on the main thread.
@interface KivarionUpdater : NSObject

/// Nil outside a packaged app and when Sparkle does not start. `quit` runs
/// before an update is installed; `finishQuit:` has to answer it later.
+ (nullable instancetype)startWithQuit:(void (^)(void))quit;

/// Loads Sparkle from the app bundle without starting it.
+ (BOOL)loadSparkle;

@property (nonatomic) BOOL automatic;
- (void)check;
/// Installs the update and starts the new version, or gives the update up.
- (void)finishQuit:(BOOL)proceed;

@end

NS_ASSUME_NONNULL_END
