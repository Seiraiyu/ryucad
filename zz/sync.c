// Times the daemon's flushes and renames (scratch, #2588).
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
static double now(void) { struct timespec t; clock_gettime(CLOCK_REALTIME, &t); return t.tv_sec * 1e3 + t.tv_nsec / 1e6; }
static void note(const char *what, double from) {
  const char *f = getenv("ZZ_SYNCLOG"); if (!f) return;
  char b[96]; int n = snprintf(b, sizeof b, "%s %.3f %.3f\n", what, from, now());
  int fd = open(f, O_WRONLY | O_CREAT | O_APPEND, 0644); if (fd < 0) return;
  if (write(fd, b, n) < 0) {} close(fd);
}
int fsync(int fd) { static int (*r)(int); if (!r) r = dlsym(RTLD_NEXT, "fsync"); double t = now(); int v = r(fd); note("fsync", t); return v; }
int fdatasync(int fd) { static int (*r)(int); if (!r) r = dlsym(RTLD_NEXT, "fdatasync"); double t = now(); int v = r(fd); note("fdatasync", t); return v; }
int rename(const char *a, const char *b) { static int (*r)(const char *, const char *); if (!r) r = dlsym(RTLD_NEXT, "rename"); double t = now(); int v = r(a, b); note("rename", t); return v; }
