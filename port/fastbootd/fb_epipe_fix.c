typedef unsigned long size_t;
extern int *__errno(void);

static inline long sc4(long n, long a0, long a1, long a2, long a3) {
    register long x8 __asm__("x8") = n;
    register long x0 __asm__("x0") = a0;
    register long x1 __asm__("x1") = a1;
    register long x2 __asm__("x2") = a2;
    register long x3 __asm__("x3") = a3;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2), "r"(x3) : "memory");
    return x0;
}

static int is_fastboot_ep(int fd) {
    if (fd <= 2) return 0;
    char path[32];
    char *p = path;
    const char *pfx = "/proc/self/fd/";
    while (*pfx) *p++ = *pfx++;
    char tmp[12];
    int n = 0, v = fd;
    do { tmp[n++] = (char)('0' + (v % 10)); v /= 10; } while (v > 0);
    while (n > 0) *p++ = tmp[--n];
    *p = 0;
    char target[128];
    long r = sc4(78 /* __NR_readlinkat */, -100 /* AT_FDCWD */, (long)path, (long)target, sizeof(target) - 1);
    if (r <= 0) return 0;
    target[r] = 0;
    const char *want = "/dev/usb-ffs/fastboot/ep";
    for (int i = 0; want[i]; i++) {
        if (i >= r || target[i] != want[i]) return 0;
    }
    return 1;
}

static void sleep_ms(long ms) {
    struct { long tv_sec; long tv_nsec; } ts;
    ts.tv_sec = ms / 1000;
    ts.tv_nsec = (ms % 1000) * 1000000L;
    sc4(101 /* __NR_nanosleep */, (long)&ts, 0, 0, 0);
}

static long do_rw(long nr, int fd, void *buf, size_t count) {
    int retries = 0;
    for (;;) {
        long r = sc4(nr, fd, (long)buf, (long)count, 0);
        if (r >= 0) return r;
        int err = (int)(-r);
        if ((err == 32 /* EPIPE */ || err == 11 /* EAGAIN */) && retries < 400 && is_fastboot_ep(fd)) {
            retries++;
            sleep_ms(5);
            continue;
        }
        *__errno() = err;
        return -1;
    }
}

long read(int fd, void *buf, size_t count) {
    return do_rw(63 /* __NR_read */, fd, buf, count);
}

long __read_chk(int fd, void *buf, size_t count, size_t buflen) {
    (void)buflen;
    return do_rw(63 /* __NR_read */, fd, buf, count);
}

long write(int fd, const void *buf, size_t count) {
    return do_rw(64 /* __NR_write */, fd, (void *)buf, count);
}

long __write_chk(int fd, const void *buf, size_t count, size_t buflen) {
    (void)buflen;
    return do_rw(64 /* __NR_write */, fd, (void *)buf, count);
}
