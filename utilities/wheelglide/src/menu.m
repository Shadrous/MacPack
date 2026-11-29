#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>

void request_access(void) {
    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}

extern void frame(void);
static NSTimer *timer;
static NSStatusItem *item;

void animate(BOOL enabled) {
    if (!enabled) {
        [timer invalidate];
        timer = nil;
    } else if (!timer) {
        timer = [NSTimer timerWithTimeInterval:1.0/120.0 repeats:YES block:^(NSTimer *sender) {
            frame();
        }];
        [[NSRunLoop mainRunLoop] addTimer:timer forMode:NSRunLoopCommonModes];
    }
}

extern void configure(double travel, BOOL inverse);
static void readCommands(void) {
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        char *line = NULL;
        size_t size = 0;
        while (getline(&line, &size, stdin) > 0) {
            double travel;
            int inverse;
            if (sscanf(line, "settings %lf %d", &travel, &inverse) == 2) {
                dispatch_async(dispatch_get_main_queue(), ^{ configure(travel, inverse != 0); });
            }
        }
        free(line);
        dispatch_async(dispatch_get_main_queue(), ^{ [NSApp terminate:nil]; });
    });
}
void run_app(BOOL managed) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        if (managed) {
            readCommands();
            puts("ready"); fflush(stdout);
            [app run];
            return;
        }
        item = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
        item.button.image = [NSImage imageWithSystemSymbolName:@"computermouse" accessibilityDescription:@"WheelGlide"];
        if (!item.button.image) item.button.title = @"WG";
        item.button.toolTip = @"WheelGlide";
        item.menu = [[NSMenu alloc] init];
        [item.menu addItemWithTitle:@"Quit WheelGlide" action:@selector(terminate:) keyEquivalent:@"q"];
        [app run];
    }
}

void show_permission_help(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [NSApp activateIgnoringOtherApps:YES];
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = @"WheelGlide needs Accessibility access";
        alert.informativeText = @"Allow WheelGlide in Privacy & Security → Accessibility so it can smooth mouse-wheel events. Then reopen WheelGlide.";
        [alert addButtonWithTitle:@"Open Accessibility Settings"];
        [alert addButtonWithTitle:@"Quit"];
        if ([alert runModal] == NSAlertFirstButtonReturn) {
            [[NSWorkspace sharedWorkspace] openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"]];
        }
    }
}
