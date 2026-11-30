// Exercise the production controller, NSTasks and menu selectors in a temporary bundle.
#define main macpack_entry
#import "../app/MacPack.m"
#undef main

@interface MenuSmoke : MacPack
@end
@implementation MenuSmoke {
    int stage;
    NSDate *deadline;
    NSImage *packImage;
    BOOL simulateMissingChargeLimit;
}
- (BOOL)standaloneUtilityIsRunning:(Utility)u {
    // The packaged monitor has no UI and can be exercised beside standalone Joule.
    return u != Joule && [super standaloneUtilityIsRunning:u];
}
- (BOOL)chargeLimitInstallationExists {
    return !simulateMissingChargeLimit && [super chargeLimitInstallationExists];
}
- (void)fail:(NSString *)reason { fprintf(stderr,"%s\n",reason.UTF8String); exit(1); }
- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    [super applicationDidFinishLaunching:notification];
    packImage = status.button.image;
    if (!packImage || charge.enabled || charge.action || chargeTask || chargeTimer ||
        status.button.title.length || panel.enabled) [self fail:@"Incorrect cold-start state"];
    [self menuWillOpen:menu];
    if (!chargeTimer || (chargeTask && ![chargeTask.arguments isEqual:@[@"status"]]))
        [self fail:@"Menu opened without a read-only charge refresh"];
    if ([self chargeLimitInstallationExists]) {
        if (!chargeInstall.hidden) [self fail:@"Existing chargelimit offered a second installation"];
        [self installChargeLimit:nil];
        if (chargeInstallTask) [self fail:@"Install attempted over an existing chargelimit"];
    }
    if ([self chargeLimitPackage]) {
        simulateMissingChargeLimit = YES;
        [self updateChargeInstallItem];
        if (chargeInstall.hidden || !chargeInstall.enabled || charge.enabled || charge.action)
            [self fail:@"Missing chargelimit has no separate install action"];
        simulateMissingChargeLimit = NO;
        [self updateChargeInstallItem];
    }
    [self menuDidClose:menu];
    if (chargeTimer) [self fail:@"Charge polling survived menu close"];
    if ([NSProcessInfo.processInfo.arguments containsObject:@"--charge-only"]) {
        deadline = [NSDate dateWithTimeIntervalSinceNow:5];
        [NSTimer scheduledTimerWithTimeInterval:0.1 repeats:YES block:^(NSTimer *timer) {
            if (self->deadline.timeIntervalSinceNow < 0) [self fail:@"Timed out reading charge status"];
            if (self->chargeTask) return;
            [timer invalidate];
            fprintf(stderr,"Charge: %s\n",self->charge.title.UTF8String);
            puts("Charge menu smoke passed.");
            [NSApp terminate:nil];
        }];
        return;
    }
    [self toggle:row[Joule]];
    [self toggle:row[Fan]];
    deadline = [NSDate dateWithTimeIntervalSinceNow:45];
    [NSTimer scheduledTimerWithTimeInterval:0.2 repeats:YES block:^(NSTimer *timer){[self check];}];
}
- (void)check {
    if (deadline.timeIntervalSinceNow < 0) [self fail:@"Timed out waiting for utility state"];
    if (stage == 0 && children[Joule].ready && fanEnabled && !children[Fan] && watts.length && !chargeTask) {
        if (status.button.image != packImage || !panel.enabled ||
            ![status.button.title containsString:watts] || ![preset isEqual:@"Default"])
            [self fail:@"Enabled controls did not reflect child state"];
        fprintf(stderr,"Charge: %s; tray: %s\n",charge.title.UTF8String,status.button.title.UTF8String);
        if (panel.submenu != jouleMenu || joulePlaceholder.hidden)
            [self fail:@"Joule details did not start as a native submenu"];
        [self menuWillOpen:jouleMenu];
        stage++;
    }
    if (stage == 1 && joulePlaceholder.hidden) {
        BOOL foundMacPack = NO;
        for (NSArray<NSMenuItem *> *section in jouleSections) {
            for (NSUInteger index = 1; index < section.count; index++) {
                NSMenuItem *reading = section[index];
                if (reading.hidden) continue;
                if (reading.enabled || reading.action) [self fail:@"Power details are actionable"];
                NSColor *color = [reading.attributedTitle attribute:NSForegroundColorAttributeName atIndex:0 effectiveRange:NULL];
                if (![color isEqual:NSColor.labelColor]) [self fail:@"Power details do not use the normal label color"];
                foundMacPack |= [reading.title hasPrefix:@"MacPack · "] && [reading.title hasSuffix:@" W"];
            }
        }
        if (!foundMacPack) [self fail:@"MacPack is missing a measured power row"];
        [self menuDidClose:jouleMenu];
        if (jouleMenuOpen) [self fail:@"Details sampling survived submenu close"];
        [self toggle:row[Joule]];
        [self toggle:row[Fan]];
        if (status.button.title.length || panel.enabled) [self fail:@"Wattage survived disable"];
        stage++;
    }
    if (stage == 2 && !children[Joule] && !children[Fan]) {
        if (![NSFileManager.defaultManager fileExistsAtPath:@"/Library/PrivilegedHelperTools/local.fan-control.helper"]) {
            // With no installed helper the request must fail before touching hardware.
            [self toggle:row[Fan]];
            stage = 3;
            return;
        }
        stage = 5;
    }
    if (stage == 3 && fanEnabled && !children[Fan]) {
        [self setPreset:[presetMenu itemWithTitle:@"Turbo"]];
        stage = 4;
    }
    if (stage == 4 && !fanPending && !children[Fan]) {
        if (!fanEnabled || ![preset isEqual:@"Default"] || note.hidden)
            [self fail:@"Uninstalled fan helper did not return an error and settle in Default"];
        [self toggle:row[Fan]];
        stage = 5;
    }
    if (stage == 5) {
        if (joulePlaceholder.hidden) [self fail:@"Joule placeholder was not restored"];
        for (NSArray<NSMenuItem *> *section in jouleSections)
            for (NSMenuItem *item in section)
                if (!item.hidden) [self fail:@"Joule detail rows survived worker shutdown"];
        puts("Menu smoke passed: native Joule rows updated, workers reaped, tray reset, charge row disabled.");
        [NSApp terminate:nil];
    }
}
@end

int main(void) { @autoreleasepool {
    signal(SIGPIPE,SIG_IGN);
    NSApplication *app=NSApplication.sharedApplication;
    [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
    MenuSmoke *delegate=[MenuSmoke new]; app.delegate=delegate;
    [app run];
    return 0;
}}
