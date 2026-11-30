#import <AppKit/AppKit.h>
#include <signal.h>
#include <sys/stat.h>

typedef NS_ENUM(NSInteger, Utility) { Joule, Wheel, Fan, Count };
static NSString *const names[] = {@"Joule", @"WheelGlide", @"Fan Control"};
static NSString *const helpers[] = {@"joule-monitor", @"WheelGlide.app/Contents/MacOS/wheelglide", @"fan-control"};
static NSString *const identifiers[] = {@"dev.joule.menubar", @"local.wheelglide.app", @"local.fan-control.app"};
static const double travels[] = {0.5, 0.75, 1, 1.25, 1.4, 1.5, 2, 3, 4};
static NSString *const chargeLimitPath = @"/usr/local/bin/chargelimit";

static NSAttributedString *readingTitle(NSString *text) {
    return [[NSAttributedString alloc] initWithString:text
        attributes:@{NSForegroundColorAttributeName: NSColor.labelColor}];
}

@interface Child : NSObject
@property NSTask *task;
@property NSFileHandle *input;
@property BOOL ready, stopping;
@end
@implementation Child
@end

@interface MacPack : NSObject <NSApplicationDelegate, NSMenuDelegate> {
    NSStatusItem *status;
    NSMenu *menu;
    NSMenuItem *row[Count], *charge, *chargeInstall, *panel, *inverse, *fanSettings, *note;
    NSMenu *jouleMenu, *travelMenu, *presetMenu;
    NSMenuItem *joulePlaceholder;
    NSArray<NSArray<NSMenuItem *> *> *jouleSections;
    Child *children[Count];
    NSString *watts, *preset, *requestedPreset;
    NSTask *chargeTask, *chargeInstallTask;
    NSTimer *chargeTimer;
    BOOL quitting, fanPending, fanEnabled, jouleMenuOpen;
}
@end

@implementation MacPack
- (NSMenuItem *)item:(NSString *)title in:(NSMenu *)parent action:(SEL)action {
    NSMenuItem *item = [parent addItemWithTitle:title action:action keyEquivalent:@""];
    item.target = self;
    return item;
}
- (NSMenu *)submenu:(NSString *)name in:(NSMenu *)parent {
    NSMenuItem *item = [self item:name in:parent action:NULL];
    item.submenu = [[NSMenu alloc] initWithTitle:name];
    item.submenu.autoenablesItems = NO;
    return item.submenu;
}
- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    [NSUserDefaults.standardUserDefaults registerDefaults:@{@"travel":@1.4, @"inverse":@YES}];
    status = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
    status.button.toolTip = @"MacPack";
    status.button.image = [NSImage imageWithSystemSymbolName:@"backpack.fill" accessibilityDescription:@"MacPack"];
    status.button.imagePosition = NSImageLeading;
    menu = [NSMenu new];
    menu.autoenablesItems = NO;
    menu.delegate = self;
    for (Utility u = Joule; u < Count; u++) {
        row[u] = [self item:names[u] in:menu action:@selector(toggle:)];
        row[u].tag = u;
        NSArray *symbols = @[@"bolt.fill", @"computermouse", @"fanblades"];
        row[u].image = [NSImage imageWithSystemSymbolName:symbols[u] accessibilityDescription:nil];
        if (u == Joule) {
            charge = [menu addItemWithTitle:@"chargelimit · checking…" action:NULL keyEquivalent:@""];
            charge.image = [NSImage imageWithSystemSymbolName:@"battery.75" accessibilityDescription:nil];
            charge.enabled = NO;
            chargeInstall = [self item:@"Install chargelimit…" in:menu action:@selector(installChargeLimit:)];
            chargeInstall.hidden = YES;
        }
    }
    [menu addItem:NSMenuItem.separatorItem];
    jouleMenu = [self submenu:@"Open Joule panel" in:menu];
    jouleMenu.delegate = self;
    panel = [menu itemWithTitle:@"Open Joule panel"];
    [self buildJouleMenu];
    NSMenu *wheelSettings = [self submenu:@"WheelGlide settings" in:menu];
    travelMenu = [self submenu:@"Wheel travel" in:wheelSettings];
    for (NSUInteger i = 0; i < sizeof(travels)/sizeof(*travels); i++) {
        [self item:[NSString stringWithFormat:@"%g×", travels[i]] in:travelMenu action:@selector(setTravel:)].tag = i;
    }
    inverse = [self item:@"Invert natural scrolling" in:wheelSettings action:@selector(setInverse:)];
    [self item:@"Open Accessibility settings…" in:wheelSettings action:@selector(accessibility:)];
    presetMenu = [self submenu:@"Fan preset" in:menu];
    fanSettings = [menu itemWithTitle:@"Fan preset"];
    for (NSString *p in @[@"Default", @"Turbo", @"Silent"])
        [self item:p in:presetMenu action:@selector(setPreset:)];
    note = [self item:@"" in:menu action:NULL];
    note.hidden = YES; note.enabled = NO;
    [menu addItem:NSMenuItem.separatorItem];
    NSMenuItem *quit = [self item:@"Quit MacPack" in:menu action:@selector(quit:)];
    quit.keyEquivalent = @"q";
    status.menu = menu;
    [self refresh];
    // Optional initial state, also used by the release benchmark.
    for (NSString *arg in NSProcessInfo.processInfo.arguments) {
        if ([arg isEqual:@"--joule"]) [self start:Joule];
        if ([arg isEqual:@"--wheel"]) [self start:Wheel];
        if ([arg isEqual:@"--fan"]) [self start:Fan];
    }
}
- (void)refresh {
    for (Utility u = Joule; u < Count; u++) {
        Child *c = children[u];
        row[u].state = c ? (c.ready && !c.stopping ? NSControlStateValueOn : NSControlStateValueMixed) : NSControlStateValueOff;
        row[u].enabled = !c.stopping;
    }
    if (fanEnabled && !children[Fan]) row[Fan].state = NSControlStateValueOn;
    BOOL jouleOn = children[Joule].ready && !children[Joule].stopping;
    NSString *label = jouleOn && watts.length ? [@" " stringByAppendingString:watts] : @"";
    status.button.title = label;
    row[Joule].title = [@"Joule" stringByAppendingString:label];
    row[Fan].title = fanEnabled && preset ? [@"Fan Control · " stringByAppendingString:preset] : @"Fan Control";
    panel.enabled = jouleOn;
    fanSettings.enabled = fanEnabled && !children[Fan].stopping && !fanPending;
    for (NSMenuItem *item in presetMenu.itemArray) item.state = [preset isEqual:item.title];
    double travel = [NSUserDefaults.standardUserDefaults doubleForKey:@"travel"];
    for (NSMenuItem *item in travelMenu.itemArray) item.state = travel == travels[item.tag];
    inverse.state = [NSUserDefaults.standardUserDefaults boolForKey:@"inverse"];
}
- (void)message:(NSString *)message {
    note.title = message ?: @"";
    note.hidden = !message.length;
    if (message) fprintf(stderr, "%s\n", message.UTF8String);
}
- (void)send:(NSString *)line to:(Utility)u {
    Child *c = children[u];
    if (!c || c.stopping) return;
    NSError *err = nil;
    if (![c.input writeData:[[line stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding] error:&err])
        [self message:err.localizedDescription];
}
- (void)settings {
    NSUserDefaults *d = NSUserDefaults.standardUserDefaults;
    [self send:[NSString stringWithFormat:@"settings %g %d", [d doubleForKey:@"travel"], [d boolForKey:@"inverse"]] to:Wheel];
    [self refresh];
}
- (void)setTravel:(NSMenuItem *)sender {
    [NSUserDefaults.standardUserDefaults setDouble:travels[sender.tag] forKey:@"travel"];
    [self settings];
}
- (void)setInverse:(id)sender {
    [NSUserDefaults.standardUserDefaults setBool:!inverse.state forKey:@"inverse"];
    [self settings];
}
- (void)accessibility:(id)sender {
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"]];
}
- (void)setPreset:(NSMenuItem *)sender {
    if (fanPending || [preset isEqual:sender.title]) return;
    fanPending = YES;
    if (children[Fan]) [self send:sender.title to:Fan];
    else {
        requestedPreset = sender.title;
        [self start:Fan];
        if (!children[Fan]) {requestedPreset = nil; fanPending = NO;}
    }
    [self refresh];
}
- (void)buildJouleMenu {
    joulePlaceholder = [jouleMenu addItemWithTitle:@"Sampling power…" action:NULL keyEquivalent:@""];
    joulePlaceholder.enabled = NO;
    joulePlaceholder.attributedTitle = readingTitle(joulePlaceholder.title);
    NSArray<NSString *> *titles = @[@"Battery", @"Apps", @"System", @"Devices"];
    const NSUInteger capacities[] = {4, 10, 4, 9};
    NSMutableArray *sections = [NSMutableArray arrayWithCapacity:titles.count];
    for (NSUInteger group = 0; group < titles.count; group++) {
        NSMenuItem *heading;
        if (@available(macOS 14.0, *)) {
            heading = [NSMenuItem sectionHeaderWithTitle:titles[group]];
            [jouleMenu addItem:heading];
        } else {
            heading = [jouleMenu addItemWithTitle:titles[group] action:NULL keyEquivalent:@""];
        }
        heading.enabled = NO;
        heading.hidden = YES;
        NSMutableArray *items = [NSMutableArray arrayWithObject:heading];
        for (NSUInteger i = 0; i < capacities[group]; i++) {
            NSMenuItem *item = [jouleMenu addItemWithTitle:@"" action:NULL keyEquivalent:@""];
            item.indentationLevel = 1;
            item.enabled = NO;
            item.hidden = YES;
            [items addObject:item];
        }
        [sections addObject:items];
    }
    jouleSections = sections;
}
- (void)setJouleSections:(NSArray *)details {
    BOOL populated = NO;
    for (NSUInteger group = 0; group < jouleSections.count; group++) {
        NSArray<NSMenuItem *> *items = jouleSections[group];
        NSArray *values = group < details.count && [details[group] isKindOfClass:NSArray.class] ? details[group] : nil;
        BOOL visible = NO;
        for (NSUInteger index = 1; index < items.count; index++) {
            id value = index <= values.count ? values[index - 1] : nil;
            NSMenuItem *item = items[index];
            BOOL hasValue = [value isKindOfClass:NSString.class] && [value length] > 0;
            if (hasValue && ![item.title isEqual:value]) item.attributedTitle = readingTitle(value);
            item.hidden = !hasValue;
            visible |= hasValue;
        }
        items.firstObject.hidden = !visible;
        populated |= visible;
    }
    NSString *placeholder = details ? @"No power details available" : @"Sampling power…";
    if (![joulePlaceholder.title isEqual:placeholder]) joulePlaceholder.attributedTitle = readingTitle(placeholder);
    joulePlaceholder.hidden = populated;
}
- (void)line:(NSString *)line utility:(Utility)u {
    Child *c = children[u];
    if (getenv("MACPACK_TRACE")) fprintf(stderr, "%s: %s\n", names[u].UTF8String, line.UTF8String);
    if ([line hasPrefix:@"error "]) {
        [self message:[line substringFromIndex:6]];
    } else if (!c.stopping) {
        if ([line isEqual:@"ready"] || [line isEqual:@"ready Default"]) {
            c.ready = YES;
            if (u == Fan) {
                fanEnabled = YES; preset = @"Default";
                if (requestedPreset) {
                    [self send:requestedPreset to:Fan]; requestedPreset = nil;
                } else { c.stopping = YES; [c.input closeFile]; }
            }
            if (u == Wheel) [self settings];
        } else if (u == Joule && [line hasPrefix:@"watts "]) {
            watts = [line substringFromIndex:6];
        } else if (u == Joule && [line hasPrefix:@"details "]) {
            NSData *data = [[line substringFromIndex:8] dataUsingEncoding:NSUTF8StringEncoding];
            id details = [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
            if ([details isKindOfClass:NSArray.class]) [self setJouleSections:details];
        } else if (u == Fan && [line hasPrefix:@"preset "]) {
            fanPending = NO; preset = [line substringFromIndex:7];
            if ([preset isEqual:@"Default"]) {c.stopping = YES; [c.input closeFile];}
        }
    }
    [self refresh];
}
- (BOOL)standaloneUtilityIsRunning:(Utility)u {
    return [NSRunningApplication runningApplicationsWithBundleIdentifier:identifiers[u]].count != 0;
}
- (void)start:(Utility)u {
    if (children[u] || quitting) return;
    if ([self standaloneUtilityIsRunning:u]) {
        [self message:[NSString stringWithFormat:@"Quit standalone %@ before enabling it here.", names[u]]]; return;
    }
    [self message:nil];
    Child *c = [Child new];
    c.task = [NSTask new];
    NSURL *url = [[NSBundle.mainBundle.bundleURL URLByAppendingPathComponent:@"Contents"] URLByAppendingPathComponent:@"Helpers"];
    c.task.executableURL = [url URLByAppendingPathComponent:helpers[u]];
    c.task.arguments = @[@"--macpack"];
    NSPipe *input = [NSPipe pipe], *output = [NSPipe pipe];
    c.input = input.fileHandleForWriting;
    c.task.standardInput = input;
    c.task.standardOutput = output;
    NSError *error;
    if (![c.task launchAndReturnError:&error]) { [self message:error.localizedDescription]; return; }
    children[u] = c;
    [self refresh];
    NSFileHandle *reader = output.fileHandleForReading;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        // A blocking pipe reader sleeps between actual messages. Each child owns
        // its complete line buffer, including during rapid disable/enable cycles.
        FILE *file = fdopen(dup(reader.fileDescriptor), "r");
        if (file) {
            char *bytes = NULL; size_t capacity = 0; ssize_t n;
            while ((n = getline(&bytes, &capacity, file)) > 0) { @autoreleasepool {
                NSString *line = [[NSString alloc] initWithBytes:bytes length:bytes[n-1]=='\n' ? n-1 : n encoding:NSUTF8StringEncoding];
                if (line) dispatch_async(dispatch_get_main_queue(), ^{
                    if (self->children[u] == c) [self line:line utility:u];
                });
            }}
            free(bytes); fclose(file);
        }
        [c.task waitUntilExit];
        dispatch_async(dispatch_get_main_queue(), ^{
            if (self->children[u] != c) return;
            if (!c.stopping && c.task.terminationStatus && self->note.hidden)
                [self message:[NSString stringWithFormat:@"%@ exited (%d)", names[u], c.task.terminationStatus]];
            self->children[u] = nil;
            if (u == Joule) {
                self->watts = nil;
                self->jouleMenuOpen = NO;
                [self setJouleSections:nil];
            }
            if (u == Fan) {
                if (c.task.terminationStatus || ![self->preset isEqual:@"Default"]) self->fanEnabled = NO;
                if (!self->fanEnabled) self->preset = nil;
                self->requestedPreset = nil; self->fanPending = NO;
            }
            [self refresh];
            if (self->quitting && !self->children[Joule] && !self->children[Wheel] && !self->children[Fan])
                [NSApp terminate:nil];
        });
    });
}
- (void)stop:(Utility)u {
    Child *c = children[u];
    if (!c || c.stopping) return;
    c.stopping = YES;
    [c.input closeFile]; // EOF also reaches the child if MacPack crashes.
    [self refresh];
}
- (void)toggle:(NSMenuItem *)sender {
    Utility u = sender.tag;
    if (u == Fan && fanEnabled) {
        fanEnabled = NO; preset = nil; requestedPreset = nil;
        [self stop:Fan]; [self refresh];
    } else if (children[u]) [self stop:u]; else [self start:u];
}
- (BOOL)chargeLimitInstallationExists {
    struct stat info;
    return lstat(chargeLimitPath.fileSystemRepresentation, &info) == 0 ||
           lstat("/Library/LaunchDaemons/local.chargelimit.plist", &info) == 0 ||
           lstat("/opt/homebrew/bin/chargelimit", &info) == 0 ||
           lstat("/usr/local/etc/chargelimit.conf", &info) == 0;
}
- (NSURL *)chargeLimitPackage {
    if (@available(macOS 15.8, *)) {
        return [NSBundle.mainBundle URLForResource:@"chargelimit" withExtension:@"pkg"];
    }
    return nil;
}
- (void)updateChargeInstallItem {
    chargeInstall.hidden = !chargeInstallTask && ([self chargeLimitInstallationExists] || ![self chargeLimitPackage]);
    chargeInstall.enabled = !chargeInstallTask;
    chargeInstall.title = chargeInstallTask ? @"Installing chargelimit…" : @"Install chargelimit…";
}
- (void)installChargeLimit:(id)sender {
    if (chargeInstallTask) return;
    NSURL *package = [self chargeLimitPackage];
    if (!package || [self chargeLimitInstallationExists]) {
        [self readCharge];
        return;
    }
    NSURL *script = [NSBundle.mainBundle URLForResource:@"InstallChargeLimit" withExtension:@"applescript"];
    if (!script) {
        [self message:@"The chargelimit installer is missing."];
        return;
    }
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:@"/usr/bin/osascript"];
    task.arguments = @[script.path, package.path];
    task.standardInput = NSFileHandle.fileHandleWithNullDevice;
    task.standardOutput = NSFileHandle.fileHandleWithNullDevice;
    task.terminationHandler = ^(NSTask *finished) {
        dispatch_async(dispatch_get_main_queue(), ^{
            self->chargeInstallTask = nil;
            if (finished.terminationStatus != 0)
                [self message:@"chargelimit installation failed."];
            [self readCharge];
        });
    };
    NSError *error = nil;
    if (![task launchAndReturnError:&error]) {
        [self message:error.localizedDescription];
        return;
    }
    chargeInstallTask = task;
    [self updateChargeInstallItem];
}
- (void)readCharge {
    [self updateChargeInstallItem];
    if (chargeTask) return;
    if (![NSFileManager.defaultManager isExecutableFileAtPath:chargeLimitPath]) {
        charge.title = [self chargeLimitInstallationExists] ? @"chargelimit · unavailable" : @"chargelimit · not installed";
        return;
    }
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:chargeLimitPath];
    // The independent chargelimit launch daemon applies the firmware setting.
    task.arguments = @[@"status"];
    task.standardInput = NSFileHandle.fileHandleWithNullDevice;
    NSPipe *out = [NSPipe pipe];
    task.standardOutput = out;
    task.standardError = NSFileHandle.fileHandleWithNullDevice;
    task.terminationHandler = ^(NSTask *finished) {
        NSString *text = [[NSString alloc] initWithData:out.fileHandleForReading.readDataToEndOfFile encoding:NSUTF8StringEncoding];
        NSString *label = @"unavailable";
        if (!finished.terminationStatus) {
            NSRegularExpression *re = [NSRegularExpression regularExpressionWithPattern:@"(?m)^limit:\\s*on \\(stop at ([0-9]+)%, resume below ([0-9]+)%\\)\\s*$" options:0 error:NULL];
            NSTextCheckingResult *m = [re firstMatchInString:text ?: @"" options:0 range:NSMakeRange(0,text.length)];
            if (m) label = [NSString stringWithFormat:@"on · stop %@%% / resume below %@%%", [text substringWithRange:[m rangeAtIndex:1]], [text substringWithRange:[m rangeAtIndex:2]]];
            else if (text.length && [text rangeOfString:@"(?m)^limit:[ \\t]*off\\b" options:NSRegularExpressionSearch].location != NSNotFound) label = @"off";
        }
        dispatch_async(dispatch_get_main_queue(), ^{
            if (self->chargeTask == finished) {
                self->chargeTask = nil; self->charge.title = [@"chargelimit · " stringByAppendingString:label];
            }
        });
    };
    if ([task launchAndReturnError:NULL]) {
        chargeTask = task;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2*NSEC_PER_SEC), dispatch_get_main_queue(), ^{
            if (self->chargeTask == task && task.running) [task terminate];
        });
    } else charge.title = @"chargelimit · unavailable";
}
- (void)menuWillOpen:(NSMenu *)sender {
    if (sender == jouleMenu) {
        jouleMenuOpen = YES;
        [self send:@"details on" to:Joule];
        return;
    }
    [self readCharge];
    [chargeTimer invalidate];
    chargeTimer = [NSTimer timerWithTimeInterval:5 repeats:YES block:^(NSTimer *timer){[self readCharge];}];
    [NSRunLoop.mainRunLoop addTimer:chargeTimer forMode:NSRunLoopCommonModes];
}
- (void)menuDidClose:(NSMenu *)sender {
    if (jouleMenuOpen) {
        jouleMenuOpen = NO;
        [self send:@"details off" to:Joule];
    }
    if (sender == menu) {
        [chargeTimer invalidate];
        chargeTimer = nil;
    }
}
- (void)quit:(id)sender { [NSApp terminate:nil]; }
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)app {
    if (!children[Joule] && !children[Wheel] && !children[Fan]) return NSTerminateNow;
    quitting = YES;
    for (Utility u = Joule; u < Count; u++) [self stop:u];
    return NSTerminateCancel;
}
@end

int main(void) { @autoreleasepool {
    signal(SIGPIPE, SIG_IGN);
    NSApplication *app = NSApplication.sharedApplication;
    [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
    MacPack *delegate = [MacPack new];
    app.delegate = delegate;
    signal(SIGTERM, SIG_IGN);
    dispatch_source_t termination = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGTERM, 0, dispatch_get_main_queue());
    dispatch_source_set_event_handler(termination, ^{ [NSApp terminate:nil]; });
    dispatch_resume(termination);
    [app run];
    dispatch_source_cancel(termination);
    (void)delegate;
    return 0;
}}
