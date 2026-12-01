// Linux River fixture. Hold only Cue's read of the selected synthetic cache file.
#define _GNU_SOURCE
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

static int points_to(const char *link, const char *target) {
    char path[PATH_MAX];
    ssize_t len = readlink(link, path, sizeof(path));
    return len >= 0 && (size_t)len == strlen(target) && !memcmp(path, target, len);
}

ssize_t read(int fd, void *buffer, size_t size) {
    const char *target = getenv("CUE_TEST_THUMBNAIL_FILE");
    if (target) {
        char link[64];
        snprintf(link, sizeof(link), "/proc/self/fd/%d", fd);
        if (points_to(link, target) && points_to("/proc/self/exe", getenv("CUE_TEST_EXECUTABLE"))) {
            const char *gate = getenv("CUE_TEST_READ_GATE");
            int entered = open(getenv("CUE_TEST_READ_ENTERED"), O_WRONLY | O_CREAT, 0600);
            if (entered >= 0) close(entered);
            while (!access(gate, F_OK)) usleep(10000);
        }
    }
    return syscall(SYS_read, fd, buffer, size);
}
