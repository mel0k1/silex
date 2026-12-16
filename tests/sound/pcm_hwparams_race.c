












 
#include "raw.h"
#define NAME "pcm_hwparams_race"

static int fd;
static int32_t *big;
static volatile int a_done;
static int64_t a_result;
static int a_err;
static double a_end;

static void *writer(void *x) {
    (void)x;
    a_err = write_frames(fd, big, 96000, &a_result);
    a_end = mono();
    a_done = 1;
    return 0;
}

int main(void) {
    fd = open(PCM_DEV, O_RDWR);
    if (fd < 0) { printf("%s: FAIL open: %s\n", NAME, strerror(errno)); return 1; }
    big = malloc(96000 * 8);
    for (int i = 0; i < 96000 * 2; i++) big[i] = (int32_t)((i / 2) % 109 < 55 ? 0x10000000 : -0x10000000);
    int r0 = set_hw(fd, ACC_RW, FMT_S32, 2, 48000, 12000, 48000);
    int r1 = set_sw(fd, 1, 0x7fffffffffffffffull, 48000);  
    int r2 = xv(fd, PREPARE, 0);
    if (r0 || r1 || r2) { printf("%s: FAIL setup %d %d %d\n", NAME, r0, r1, r2); return 1; }
    pthread_t t;
    pthread_create(&t, 0, writer, 0);
    usleep(100000);
    int blocked = !a_done;
    int st0 = pcm_state(fd);
    double t0 = mono();
    int h = set_hw(fd, ACC_RW, FMT_U8, 1, 48000, 1200, 4800);
    int s = set_sw(fd, 1200, ~0ull, ~0ull);
    int p = xv(fd, PREPARE, 0);
    int st = xv(fd, START, 0);
    pthread_join(t, 0);
    int state = pcm_state(fd);
    uint8_t sb[152];
    uint64_t appl = ioctl(fd, STATUS, sb) == 0 ? *(uint64_t *)(sb + 40) : ~0ull;
    xv(fd, DROP, 0);
    close(fd);
    int refused = h == -EBADFD && a_err == 0 && a_result == 48000 && state == ST_OPEN;
    int continued = h == 0 && s == 0 && p == 0 && st == 0 && a_err == 0 && a_result == 96000 && state == ST_RUNNING && appl == 48000;
    int ok = blocked && st0 == ST_PREPARED && (refused || continued);
    printf("%s: %s writer blocked %d in state %s; HW_PARAMS %d, SW_PARAMS %d, PREPARE %d, START %d under it; "
           "write returned %lld frames (err %d) %.1f s later; state %s, appl_ptr %lld; %s\n", NAME, ok ? "PASS" : "FAIL", blocked,
           st0 >= 0 ? st_name[st0] : "?", h, s, p, st, (long long)a_result, a_err, a_end - t0, state >= 0 ? st_name[state] : "?",
           (long long)appl, refused ? "the driver refused the new setup (data queued)" : continued ? "the write went on in the new format" : "unexpected");
    return !ok;
}
