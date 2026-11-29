// Exercise the production controller, NSTasks and menu selectors in a temporary bundle.
#define main macpack_entry
#import "../app/MacPack.m"
#undef main

@interface MenuSmoke : MacPack
@end
@implementation MenuSmoke {
    int stage;
    NSDate *deadline;
}
- (void)fail:(NSString *)reason { fprintf(stderr,"%s\n",reason.UTF8String); exit(1); }
- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    [super applicationDidFinishLaunching:notification];
    if (charge.enabled || status.button.title.length || panel.enabled) [self fail:@"Incorrect cold-start state"];
    [self readCharge];
    [self toggle:row[Joule]];
    [self toggle:row[Fan]];
    deadline = [NSDate dateWithTimeIntervalSinceNow:45];
    [NSTimer scheduledTimerWithTimeInterval:0.2 repeats:YES block:^(NSTimer *timer){[self check];}];
}
- (void)check {
    if (deadline.timeIntervalSinceNow < 0) [self fail:@"Timed out waiting for utility state"];
    if (stage == 0 && children[Joule].ready && fanEnabled && !children[Fan] && watts.length && !chargeTask) {
        if (!panel.enabled || ![status.button.title containsString:watts] || ![preset isEqual:@"Default"])
            [self fail:@"Enabled controls did not reflect child state"];
        fprintf(stderr,"Charge: %s; tray: %s\n",charge.title.UTF8String,status.button.title.UTF8String);
        [self openPanel:nil];
        stage++;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2*NSEC_PER_SEC),dispatch_get_main_queue(),^{
            [self toggle:self->row[Joule]]; [self toggle:self->row[Fan]];
            if (self->status.button.title.length || self->panel.enabled) [self fail:@"Wattage survived disable"];
            self->stage++;
        });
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
        puts("Menu smoke passed: workers reaped, tray reset, charge row disabled.");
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
