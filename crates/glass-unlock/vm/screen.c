// For the VM tests: locks the screen, and types at it as a person would.
//   screen lock | screen type <text>   (type ends with Return; "" is Return alone)
#include <ApplicationServices/ApplicationServices.h>
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static void press(CGKeyCode code, UniChar c) {
  for (int down = 1; down >= 0; down--) {
    CGEventRef e = CGEventCreateKeyboardEvent(NULL, code, down);
    if (c) CGEventKeyboardSetUnicodeString(e, 1, &c);
    CGEventPost(kCGHIDEventTap, e);
    CFRelease(e);
    usleep(15000);
  }
}

int main(int argc, char **argv) {
  if (argc == 2 && !strcmp(argv[1], "lock")) {
    void *login = dlopen("/System/Library/PrivateFrameworks/login.framework/Versions/Current/login", RTLD_LAZY);
    int (*lock)(void) = (int (*)(void))dlsym(login, "SACLockScreenImmediate");
    return lock ? lock() : 1;
  }
  if (argc == 3 && !strcmp(argv[1], "type")) {
    if (!CGPreflightPostEventAccess()) return fprintf(stderr, "no Accessibility permission\n"), 1;
    for (char *c = argv[2]; *c; c++) press(0, *c);
    press(36, 0);
    return 0;
  }
  // The user's data-protection keybag: 0 open, 1 locked, 3 no password set.
  if (argc == 2 && !strcmp(argv[1], "keybag")) {
    void *mkb = dlopen("/System/Library/PrivateFrameworks/MobileKeyBag.framework/MobileKeyBag", RTLD_LAZY);
    int (*state)(CFDictionaryRef) = mkb ? (int (*)(CFDictionaryRef))dlsym(mkb, "MKBGetDeviceLockState") : NULL;
    return printf("%d\n", state ? state(NULL) : -99), 0;
  }
  return 2;
}
