/* Integer-weight area pool of a 1080p RGB stream.
   Research frames only: no audio, no container, no encoder admission.
   Reads raw rgb24 frames on stdin. */
#include <errno.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { MAX_FRAMES = 512, RUNGS = 4, GRID_X = 16, GRID_Y = 9, FLAT_RANGE = 8 };

static const int RUNG_W[RUNGS] = {1920, 1280, 854, 426};
static const int RUNG_H[RUNGS] = {1080, 720, 480, 240};
static const char *RUNG_NAME[RUNGS] = {"1080p", "720p", "480p", "240p"};

typedef struct {
    int n_out;
    int *off;
    int *idx;
    int *wgt;
} Axis;

typedef struct {
    double mad, left, flat16, flat64, cell_p50, clip, active, hf;
} Row;

static void die(const char *msg) {
    fprintf(stderr, "rung: %s\n", msg);
    exit(1);
}

static int cmp_double(const void *a, const void *b) {
    double x = *(const double *)a, y = *(const double *)b;
    return (x > y) - (x < y);
}

static int build_axis(Axis *a, int n_in, int n_out) {
    int cap = n_in + 2 * n_out + 8;
    a->n_out = n_out;
    a->off = calloc((size_t)n_out + 1, sizeof(int));
    a->idx = calloc((size_t)cap, sizeof(int));
    a->wgt = calloc((size_t)cap, sizeof(int));
    if (!a->off || !a->idx || !a->wgt) die("out of memory");
    int n = 0;
    for (int ox = 0; ox < n_out; ox++) {
        a->off[ox] = n;
        int a0 = ox * n_in;
        int a1 = a0 + n_in;
        int sum = 0;
        for (int ix = 0; ix < n_in; ix++) {
            int left = ix * n_out;
            int right = left + n_out;
            if (right <= a0) continue;
            if (left >= a1) break;
            int lo = left > a0 ? left : a0;
            int hi = right < a1 ? right : a1;
            if (hi <= lo) continue;
            if (n >= cap) die("axis overflow");
            a->idx[n] = ix;
            a->wgt[n] = hi - lo;
            sum += hi - lo;
            n++;
        }
        if (sum != n_in) die("area weights do not cover the input");
    }
    a->off[n_out] = n;
    return 0;
}

static void area_down(const uint8_t *src, int sw, int sh, const Axis *ax, const Axis *ay,
                      uint8_t *dst) {
    const uint64_t total = (uint64_t)sw * (uint64_t)sh;
    const int dw = ax->n_out;
    const int dh = ay->n_out;
    for (int oy = 0; oy < dh; oy++) {
        for (int ox = 0; ox < dw; ox++) {
            uint64_t acc[3] = {0, 0, 0};
            for (int yy = ay->off[oy]; yy < ay->off[oy + 1]; yy++) {
                int iy = ay->idx[yy];
                int wy = ay->wgt[yy];
                const uint8_t *row = src + ((size_t)iy * (size_t)sw) * 3u;
                for (int xx = ax->off[ox]; xx < ax->off[ox + 1]; xx++) {
                    uint64_t w = (uint64_t)wy * (uint64_t)ax->wgt[xx];
                    const uint8_t *p = row + ax->idx[xx] * 3;
                    acc[0] += w * p[0];
                    acc[1] += w * p[1];
                    acc[2] += w * p[2];
                }
            }
            uint8_t *o = dst + ((size_t)oy * (size_t)dw + (size_t)ox) * 3u;
            for (int c = 0; c < 3; c++) o[c] = (uint8_t)((acc[c] + total / 2) / total);
        }
    }
}

static void map_input_to_output(const Axis *ax, int n_in, int *out_of_in) {
    for (int i = 0; i < n_in; i++) out_of_in[i] = 0;
    int *best = calloc((size_t)n_in, sizeof(int));
    if (!best) die("out of memory");
    for (int ox = 0; ox < ax->n_out; ox++) {
        for (int k = ax->off[ox]; k < ax->off[ox + 1]; k++) {
            int ix = ax->idx[k];
            if (ax->wgt[k] > best[ix]) {
                best[ix] = ax->wgt[k];
                out_of_in[ix] = ox;
            }
        }
    }
    free(best);
}

static double hf_mae(const uint8_t *src, int sw, int sh, const uint8_t *small, int dw,
                     const int *ox_of, const int *oy_of) {
    uint64_t sum = 0;
    uint64_t n = 0;
    for (int y = 0; y < sh; y++) {
        int oy = oy_of[y];
        for (int x = 0; x < sw; x++) {
            const uint8_t *a = src + ((size_t)y * (size_t)sw + (size_t)x) * 3u;
            const uint8_t *b = small + ((size_t)oy * (size_t)dw + (size_t)ox_of[x]) * 3u;
            for (int c = 0; c < 3; c++) {
                sum += (uint64_t)abs((int)a[c] - (int)b[c]);
                n++;
            }
        }
    }
    return (double)sum / (double)n;
}

static void cell_edges(int n, int parts, int *edges) {
    int prev = -1;
    for (int i = 0; i <= parts; i++) {
        int e = (int)((i * n + parts / 2) / parts);
        if (e <= prev) e = prev + 1;
        if (e > n) e = n;
        edges[i] = e;
        prev = e;
    }
    edges[0] = 0;
    edges[parts] = n;
}

static void frame_stats(const uint8_t *f, const uint8_t *prev, int w, int h, Row *row) {
    const size_t n = (size_t)w * (size_t)h;
    uint64_t clip = 0, left = 0, left_n = 0, mad = 0;
    for (int y = 0; y < h; y++) {
        const uint8_t *rowp = f + (size_t)y * (size_t)w * 3u;
        const uint8_t *pr = prev ? prev + (size_t)y * (size_t)w * 3u : NULL;
        for (int x = 0; x < w; x++) {
            const uint8_t *p = rowp + x * 3;
            for (int c = 0; c < 3; c++) {
                if (p[c] == 0 || p[c] == 255) clip++;
                if (prev) mad += (uint64_t)abs((int)p[c] - (int)pr[c]);
            }
            if (x) {
                const uint8_t *q = p - 3;
                for (int c = 0; c < 3; c++) left += (uint64_t)abs((int)p[c] - (int)q[c]);
                left_n += 3;
            }
        }
    }
    row->clip = (double)clip / (double)(n * 3u);
    row->left = left_n ? (double)left / (double)left_n : 0;
    row->mad = prev ? (double)mad / (double)(n * 3u) : 0;

    int ys[GRID_Y + 1], xs[GRID_X + 1];
    cell_edges(h, GRID_Y, ys);
    cell_edges(w, GRID_X, xs);
    double ranges[GRID_X * GRID_Y];
    int flat = 0, cells = 0;
    for (int gy = 0; gy < GRID_Y; gy++) {
        for (int gx = 0; gx < GRID_X; gx++) {
            int x0 = xs[gx], x1 = xs[gx + 1], y0 = ys[gy], y1 = ys[gy + 1];
            if (x1 <= x0 || y1 <= y0) continue;
            int mn[3] = {255, 255, 255}, mx[3] = {0, 0, 0};
            for (int y = y0; y < y1; y++) {
                for (int x = x0; x < x1; x++) {
                    const uint8_t *p = f + ((size_t)y * (size_t)w + (size_t)x) * 3u;
                    for (int c = 0; c < 3; c++) {
                        if (p[c] < mn[c]) mn[c] = p[c];
                        if (p[c] > mx[c]) mx[c] = p[c];
                    }
                }
            }
            int range = 0;
            for (int c = 0; c < 3; c++)
                if (mx[c] - mn[c] > range) range = mx[c] - mn[c];
            ranges[cells] = (double)range;
            if (range <= FLAT_RANGE) flat++;
            cells++;
        }
    }
    row->flat16 = cells ? (double)flat / (double)cells : 0;
    qsort(ranges, (size_t)cells, sizeof(double), cmp_double);
    row->cell_p50 = cells ? ranges[cells / 2] : 0;

    int tw = w / 64, th = h / 64;
    int tiles = tw * th, flat64 = 0;
    for (int ty = 0; ty < th; ty++) {
        for (int tx = 0; tx < tw; tx++) {
            int mn[3] = {255, 255, 255}, mx[3] = {0, 0, 0};
            for (int y = ty * 64; y < (ty + 1) * 64; y++) {
                for (int x = tx * 64; x < (tx + 1) * 64; x++) {
                    const uint8_t *p = f + ((size_t)y * (size_t)w + (size_t)x) * 3u;
                    for (int c = 0; c < 3; c++) {
                        if (p[c] < mn[c]) mn[c] = p[c];
                        if (p[c] > mx[c]) mx[c] = p[c];
                    }
                }
            }
            int range = 0;
            for (int c = 0; c < 3; c++)
                if (mx[c] - mn[c] > range) range = mx[c] - mn[c];
            if (range <= FLAT_RANGE) flat64++;
        }
    }
    row->flat64 = tiles ? (double)flat64 / (double)tiles : 0;

    int top = 0, bot = h - 1, left_e = 0, right_e = w - 1;
    for (int y = 0; y < h; y++) {
        uint64_t s = 0;
        const uint8_t *rowp = f + (size_t)y * (size_t)w * 3u;
        for (size_t i = 0; i < (size_t)w * 3u; i++) s += rowp[i];
        if (s >= 8ull * (unsigned)w * 3ull) {
            top = y;
            break;
        }
    }
    for (int y = h - 1; y >= 0; y--) {
        uint64_t s = 0;
        const uint8_t *rowp = f + (size_t)y * (size_t)w * 3u;
        for (size_t i = 0; i < (size_t)w * 3u; i++) s += rowp[i];
        if (s >= 8ull * (unsigned)w * 3ull) {
            bot = y;
            break;
        }
    }
    for (int x = 0; x < w; x++) {
        uint64_t s = 0;
        for (int y = 0; y < h; y++) {
            const uint8_t *p = f + ((size_t)y * (size_t)w + (size_t)x) * 3u;
            s += (uint64_t)p[0] + p[1] + p[2];
        }
        if (s >= 8ull * (unsigned)h * 3ull) {
            left_e = x;
            break;
        }
    }
    for (int x = w - 1; x >= 0; x--) {
        uint64_t s = 0;
        for (int y = 0; y < h; y++) {
            const uint8_t *p = f + ((size_t)y * (size_t)w + (size_t)x) * 3u;
            s += (uint64_t)p[0] + p[1] + p[2];
        }
        if (s >= 8ull * (unsigned)h * 3ull) {
            right_e = x;
            break;
        }
    }
    double aw = (bot >= top && right_e >= left_e) ? (double)(bot - top + 1) * (double)(right_e - left_e + 1) : 0;
    row->active = aw / (double)n;
    row->hf = 0;
}

static void self_check(void) {
    uint8_t src[2 * 2 * 3];
    for (int i = 0; i < 4; i++)
        for (int c = 0; c < 3; c++) src[i * 3 + c] = (uint8_t)(i * 10);
    Axis ax, ay;
    build_axis(&ax, 2, 1);
    build_axis(&ay, 2, 1);
    uint8_t dst[3];
    area_down(src, 2, 2, &ax, &ay, dst);
    for (int c = 0; c < 3; c++)
        if (dst[c] != 15) die("area pool self-check failed");
    free(ax.off); free(ax.idx); free(ax.wgt);
    free(ay.off); free(ay.idx); free(ay.wgt);
}

static int read_full(uint8_t *dst, size_t n) {
    size_t got = 0;
    while (got < n) {
        size_t r = fread(dst + got, 1, n - got, stdin);
        if (r == 0) return got == 0 ? 0 : -1;
        got += r;
    }
    return 1;
}

static double mean_of(const Row *rows, int n, int skip0, double (*field)(const Row *)) {
    double s = 0;
    int c = 0;
    for (int i = skip0 ? 1 : 0; i < n; i++) {
        s += field(&rows[i]);
        c++;
    }
    return c ? s / c : 0;
}
static double f_mad(const Row *r) { return r->mad; }
static double f_left(const Row *r) { return r->left; }
static double f_flat16(const Row *r) { return r->flat16; }
static double f_flat64(const Row *r) { return r->flat64; }
static double f_cell_p50(const Row *r) { return r->cell_p50; }
static double f_clip(const Row *r) { return r->clip; }
static double f_active(const Row *r) { return r->active; }
static double f_hf(const Row *r) { return r->hf; }

static double percentile(const Row *rows, int n, double (*field)(const Row *), double p) {
    double *v = malloc((size_t)(n - 1) * sizeof(double));
    if (!v) die("out of memory");
    for (int i = 1; i < n; i++) v[i - 1] = field(&rows[i]);
    qsort(v, (size_t)(n - 1), sizeof(double), cmp_double);
    int idx = (int)((n - 1) * p);
    if (idx >= n - 1) idx = n - 2;
    if (idx < 0) idx = 0;
    double out = v[idx];
    free(v);
    return out;
}

static const double *g_rank_key;

static int cmp_idx(const void *a, const void *b) {
    int ia = *(const int *)a, ib = *(const int *)b;
    if (g_rank_key[ia] < g_rank_key[ib]) return -1;
    if (g_rank_key[ia] > g_rank_key[ib]) return 1;
    return ia - ib;
}

static void ranks(const double *v, int n, double *r) {
    int *idx = malloc((size_t)n * sizeof(int));
    if (!idx) die("out of memory");
    for (int i = 0; i < n; i++) idx[i] = i;
    g_rank_key = v;
    qsort(idx, (size_t)n, sizeof(int), cmp_idx);
    int i = 0;
    while (i < n) {
        int j = i + 1;
        while (j < n && v[idx[j]] == v[idx[i]]) j++;
        double avg = 0.5 * ((double)(i + 1) + (double)j);
        for (int k = i; k < j; k++) r[idx[k]] = avg;
        i = j;
    }
    free(idx);
}

static double pearson(const double *a, const double *b, int n) {
    double ma = 0, mb = 0;
    for (int i = 0; i < n; i++) {
        ma += a[i];
        mb += b[i];
    }
    ma /= n;
    mb /= n;
    double num = 0, da = 0, db = 0;
    for (int i = 0; i < n; i++) {
        double xa = a[i] - ma, xb = b[i] - mb;
        num += xa * xb;
        da += xa * xa;
        db += xb * xb;
    }
    if (da < 1e-18 && db < 1e-18) return 1;
    if (da < 1e-18 || db < 1e-18) return 0;
    return num / sqrt(da * db);
}

static double spearman(const double *a, const double *b, int n) {
    double *ra = malloc((size_t)n * sizeof(double));
    double *rb = malloc((size_t)n * sizeof(double));
    if (!ra || !rb) die("out of memory");
    ranks(a, n, ra);
    ranks(b, n, rb);
    double c = pearson(ra, rb, n);
    free(ra);
    free(rb);
    return c;
}

static void column(const Row *rows, int n, int skip0, double (*field)(const Row *), double *dst) {
    int k = 0;
    for (int i = skip0; i < n; i++) dst[k++] = field(&rows[i]);
}

static int detect_cuts(const double *d, int n, int *out) {
    int last = 0, k = 0;
    for (int t = 1; t < n; t++) {
        if (d[t] < 12.0 || t - last < 3) continue;
        int lo = t - 6;
        if (lo < 1) lo = 1;
        int hi = t + 7;
        if (hi > n) hi = n;
        double local[16];
        int m = 0;
        for (int u = lo; u < hi; u++)
            if (u != t) local[m++] = d[u];
        qsort(local, (size_t)m, sizeof(double), cmp_double);
        double median = m ? local[m / 2] : 0;
        if (d[t] >= 3.0 * median) {
            out[k++] = t;
            last = t;
        }
    }
    return k;
}

static int match_cuts(const int *a, int na, const int *b, int nb) {
    unsigned char used[MAX_FRAMES] = {0};
    int tp = 0;
    for (int i = 0; i < na; i++) {
        int best = -1, bestd = 2;
        for (int j = 0; j < nb; j++) {
            if (used[j]) continue;
            int dd = abs(a[i] - b[j]);
            if (dd <= 1 && dd < bestd) {
                bestd = dd;
                best = j;
            }
        }
        if (best >= 0) {
            used[best] = 1;
            tp++;
        }
    }
    return tp;
}

static int holds(const Row *rows, int n) {
    int h = 0;
    for (int i = 1; i < n; i++)
        if (rows[i].mad < 1.0) h++;
    return h;
}

int main(int argc, char **argv) {
    if (argc != 4) die("usage: rung WIDTH HEIGHT OUTDIR");
    int sw = atoi(argv[1]), sh = atoi(argv[2]);
    if (sw != 1920 || sh != 1080) die("this probe expects 1920x1080");
    self_check();

    Axis ax[RUNGS], ay[RUNGS];
    int *ox_of[RUNGS], *oy_of[RUNGS];
    uint8_t *small[RUNGS], *small_prev[RUNGS];
    for (int r = 1; r < RUNGS; r++) {
        build_axis(&ax[r], sw, RUNG_W[r]);
        build_axis(&ay[r], sh, RUNG_H[r]);
        ox_of[r] = malloc((size_t)sw * sizeof(int));
        oy_of[r] = malloc((size_t)sh * sizeof(int));
        small[r] = malloc((size_t)RUNG_W[r] * (size_t)RUNG_H[r] * 3u);
        small_prev[r] = malloc((size_t)RUNG_W[r] * (size_t)RUNG_H[r] * 3u);
        if (!ox_of[r] || !oy_of[r] || !small[r] || !small_prev[r]) die("out of memory");
        map_input_to_output(&ax[r], sw, ox_of[r]);
        map_input_to_output(&ay[r], sh, oy_of[r]);
    }

    size_t frame_bytes = (size_t)sw * (size_t)sh * 3u;
    uint8_t *cur = malloc(frame_bytes);
    uint8_t *prev = malloc(frame_bytes);
    if (!cur || !prev) die("out of memory");

    Row rows[RUNGS][MAX_FRAMES];
    int n = 0;
    while (n < MAX_FRAMES) {
        int rc = read_full(cur, frame_bytes);
        if (rc == 0) break;
        if (rc < 0) die("short frame from decoder");
        frame_stats(cur, n ? prev : NULL, sw, sh, &rows[0][n]);
        for (int r = 1; r < RUNGS; r++) {
            area_down(cur, sw, sh, &ax[r], &ay[r], small[r]);
            frame_stats(small[r], n ? small_prev[r] : NULL, RUNG_W[r], RUNG_H[r], &rows[r][n]);
            rows[r][n].hf = hf_mae(cur, sw, sh, small[r], RUNG_W[r], ox_of[r], oy_of[r]);
            memcpy(small_prev[r], small[r], (size_t)RUNG_W[r] * (size_t)RUNG_H[r] * 3u);
        }
        uint8_t *swap = prev;
        prev = cur;
        cur = swap;
        n++;
    }
    if (n < 2) die("need at least two frames");

    char path[1024];
    snprintf(path, sizeof path, "%s/series.csv", argv[3]);
    FILE *csv = fopen(path, "w");
    if (!csv) die("cannot write series.csv");
    fprintf(csv, "frame,rung,mad,left,flat16,flat64,cell_p50,clip,active,hf_mae\n");
    for (int i = 0; i < n; i++)
        for (int r = 0; r < RUNGS; r++)
            fprintf(csv, "%d,%s,%.6f,%.6f,%.6f,%.6f,%.3f,%.6f,%.6f,%.6f\n", i, RUNG_NAME[r],
                    rows[r][i].mad, rows[r][i].left, rows[r][i].flat16, rows[r][i].flat64,
                    rows[r][i].cell_p50, rows[r][i].clip, rows[r][i].active, rows[r][i].hf);
    fclose(csv);

    int cuts[RUNGS][MAX_FRAMES], nc[RUNGS];
    double mad_col[RUNGS][MAX_FRAMES];
    for (int r = 0; r < RUNGS; r++) {
        column(rows[r], n, 0, f_mad, mad_col[r]);
        nc[r] = detect_cuts(mad_col[r], n, cuts[r]);
    }

    int m = n - 1;
    double col_a[MAX_FRAMES], col_b[MAX_FRAMES];
    double sp_mad[RUNGS], sp_left[RUNGS], sp_flat[RUNGS], sp_f64[RUNGS];
    for (int r = 0; r < RUNGS; r++) {
        column(rows[0], n, 1, f_mad, col_a);
        column(rows[r], n, 1, f_mad, col_b);
        sp_mad[r] = spearman(col_a, col_b, m);
        column(rows[0], n, 0, f_left, col_a);
        column(rows[r], n, 0, f_left, col_b);
        sp_left[r] = spearman(col_a, col_b, n);
        column(rows[0], n, 0, f_flat16, col_a);
        column(rows[r], n, 0, f_flat16, col_b);
        sp_flat[r] = spearman(col_a, col_b, n);
        column(rows[0], n, 0, f_flat64, col_a);
        column(rows[r], n, 0, f_flat64, col_b);
        sp_f64[r] = spearman(col_a, col_b, n);
    }

    int tp[RUNGS];
    double prec[RUNGS], rec[RUNGS];
    for (int r = 0; r < RUNGS; r++) {
        tp[r] = match_cuts(cuts[0], nc[0], cuts[r], nc[r]);
        prec[r] = nc[r] ? (double)tp[r] / (double)nc[r] : (nc[0] ? 0 : 1);
        rec[r] = nc[0] ? (double)tp[r] / (double)nc[0] : (nc[r] ? 0 : 1);
    }
    int cuts_powered = nc[0] >= 3;

    snprintf(path, sizeof path, "%s/telemetry.json", argv[3]);
    FILE *js = fopen(path, "w");
    if (!js) die("cannot write telemetry.json");
    fprintf(js, "{\n  \"window_s\": 15,\n  \"frames\": %d,\n  \"flat_range\": %d,\n", n, FLAT_RANGE);
    fprintf(js, "  \"cut_rule\": \"full-frame RGB MAD >= 12 and >= 3x local median, gap >= 3, match +/-1\",\n");
    fprintf(js, "  \"rungs\": [\n");
    for (int r = 0; r < RUNGS; r++) {
        double f1 = (prec[r] + rec[r]) > 0 ? 2 * prec[r] * rec[r] / (prec[r] + rec[r]) : 0;
        int pass_mad = sp_mad[r] >= 0.90;
        int pass_flat = sp_flat[r] >= 0.80;
        int pass_left = sp_left[r] >= 0.80;
        double contrast = mean_of(rows[0], n, 0, f_left) > 0
                              ? mean_of(rows[r], n, 0, f_left) / mean_of(rows[0], n, 0, f_left)
                              : 1;
        int pass_contrast = contrast >= 0.50;
        int pass_active = fabs(mean_of(rows[r], n, 0, f_active) - mean_of(rows[0], n, 0, f_active)) <= 0.02;
        int pass_cuts = !cuts_powered || (prec[r] >= 0.85 && rec[r] >= 0.85);
        int usable = pass_mad && pass_flat && pass_left && pass_contrast && pass_active && pass_cuts;
        fprintf(js, "    {\"name\": \"%s\", \"width\": %d, \"height\": %d,\n", RUNG_NAME[r], RUNG_W[r], RUNG_H[r]);
        fprintf(js, "     \"mean_mad\": %.6f, \"p10_mad\": %.6f, \"p50_mad\": %.6f, \"p90_mad\": %.6f,\n",
                mean_of(rows[r], n, 1, f_mad), percentile(rows[r], n, f_mad, 0.10),
                percentile(rows[r], n, f_mad, 0.50), percentile(rows[r], n, f_mad, 0.90));
        fprintf(js, "     \"holds\": %d, \"hold_frac\": %.6f,\n", holds(rows[r], n),
                (double)holds(rows[r], n) / (double)m);
        fprintf(js, "     \"mean_left\": %.6f, \"contrast_retention\": %.6f,\n", mean_of(rows[r], n, 0, f_left), contrast);
        fprintf(js, "     \"mean_flat16\": %.6f, \"mean_flat64\": %.6f, \"mean_cell_p50\": %.6f,\n",
                mean_of(rows[r], n, 0, f_flat16), mean_of(rows[r], n, 0, f_flat64),
                mean_of(rows[r], n, 0, f_cell_p50));
        fprintf(js, "     \"mean_clip\": %.6f, \"mean_active\": %.6f, \"mean_hf_mae\": %.6f,\n",
                mean_of(rows[r], n, 0, f_clip), mean_of(rows[r], n, 0, f_active), mean_of(rows[r], n, 0, f_hf));
        fprintf(js, "     \"spearman_mad\": %.6f, \"spearman_left\": %.6f, \"spearman_flat16\": %.6f, \"spearman_flat64\": %.6f,\n",
                sp_mad[r], sp_left[r], sp_flat[r], sp_f64[r]);
        fprintf(js, "     \"cuts\": %d, \"cut_matches\": %d, \"cut_precision\": %.6f, \"cut_recall\": %.6f, \"cut_f1\": %.6f,\n",
                nc[r], tp[r], prec[r], rec[r], f1);
        fprintf(js, "     \"cut_frames\": [");
        for (int i = 0; i < nc[r]; i++) fprintf(js, "%s%d", i ? ", " : "", cuts[r][i]);
        fprintf(js, "],\n");
        fprintf(js, "     \"pass_mad\": %s, \"pass_flat16\": %s, \"pass_left\": %s, \"pass_contrast\": %s, \"pass_active\": %s, \"pass_cuts\": %s,\n",
                pass_mad ? "true" : "false", pass_flat ? "true" : "false", pass_left ? "true" : "false",
                pass_contrast ? "true" : "false", pass_active ? "true" : "false", pass_cuts ? "true" : "false");
        fprintf(js, "     \"usable_research_picture\": %s}", usable ? "true" : "false");
        fprintf(js, "%s\n", r + 1 < RUNGS ? "," : "");
    }
    fprintf(js, "  ],\n  \"cuts_powered\": %s\n}\n", cuts_powered ? "true" : "false");
    fclose(js);

    snprintf(path, sizeof path, "%s/REPORT.md", argv[3]);
    FILE *md = fopen(path, "w");
    if (!md) die("cannot write REPORT.md");
    fprintf(md, "# Downscale research frames, first 15 seconds\n\n");
    fprintf(md, "Source window: the first 15 seconds of the 1080p picture, streamed to RGB and area-pooled. ");
    fprintf(md, "The small frames were not encoded, not muxed, and not given an audio track. ");
    fprintf(md, "%d frames at the decoder's picture rate.\n\n", n);
    fprintf(md, "Gates, fixed before the run: temporal-activity Spearman ≥ 0.90, ");
    fprintf(md, "scale-free flatness Spearman ≥ 0.80, left-neighbor Spearman ≥ 0.80, ");
    fprintf(md, "left-neighbor level at least half of 1080p, active-picture fraction within 0.02, ");
    fprintf(md, "and cut precision/recall ≥ 0.85 when 1080p has at least 3 cuts. ");
    fprintf(md, "Cut rule is the existing thumbnail estimator applied to full-frame RGB mean absolute difference ");
    fprintf(md, "(at least 12 levels and at least 3× the local median, 3 frames apart). A match is ±1 frame.\n\n");
    fprintf(md, "Flat means a cell's widest channel range is ≤ %d. The scale-free grid is 16×9. ", FLAT_RANGE);
    fprintf(md, "The 64×64 figure uses only whole tiles, so it is an encoder-block signal and is not required to match across sizes.\n\n");
    fprintf(md, "| Rung | Activity ρ | Flat ρ | Spatial ρ | Contrast kept | High-frequency error | Active | Cuts | Research picture |\n");
    fprintf(md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for (int r = 0; r < RUNGS; r++) {
        double contrast = mean_of(rows[r], n, 0, f_left) / mean_of(rows[0], n, 0, f_left);
        double f1 = (prec[r] + rec[r]) > 0 ? 2 * prec[r] * rec[r] / (prec[r] + rec[r]) : 0;
        int pass_mad = sp_mad[r] >= 0.90;
        int pass_flat = sp_flat[r] >= 0.80;
        int pass_left = sp_left[r] >= 0.80;
        int pass_contrast = contrast >= 0.50;
        int pass_active = fabs(mean_of(rows[r], n, 0, f_active) - mean_of(rows[0], n, 0, f_active)) <= 0.02;
        int pass_cuts = !cuts_powered || (prec[r] >= 0.85 && rec[r] >= 0.85);
        int usable = pass_mad && pass_flat && pass_left && pass_contrast && pass_active && pass_cuts;
        fprintf(md, "| %s %dx%d | %.3f | %.3f | %.3f | %.2f | %.2f | %.3f | %d (F1 %.2f) | %s |\n",
                RUNG_NAME[r], RUNG_W[r], RUNG_H[r], sp_mad[r], sp_flat[r], sp_left[r], contrast,
                mean_of(rows[r], n, 0, f_hf), mean_of(rows[r], n, 0, f_active), nc[r], f1,
                r == 0 ? "reference" : (usable ? "usable" : "not usable"));
    }
    fprintf(md, "\nActivity ρ is Spearman against the 1080p per-frame series. ");
    fprintf(md, "High-frequency error is the mean absolute difference between each full-frame sample and the pooled sample that covers it, in 8-bit levels.\n\n");
    fprintf(md, "## Levels an encoder can read\n\n");
    fprintf(md, "These are properties of the sample grid. They do not name what is in the picture.\n\n");
    fprintf(md, "| Rung | Motion p10 | Motion p50 | Motion p90 | Holds | Flat cells | Flat 64px tiles | Left-neighbor | Clipped samples |\n");
    fprintf(md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for (int r = 0; r < RUNGS; r++) {
        fprintf(md, "| %s | %.2f | %.2f | %.2f | %.1f%% | %.1f%% | %.1f%% | %.2f | %.2f%% |\n",
                RUNG_NAME[r], percentile(rows[r], n, f_mad, 0.10), percentile(rows[r], n, f_mad, 0.50),
                percentile(rows[r], n, f_mad, 0.90), 100.0 * (double)holds(rows[r], n) / (double)m,
                100.0 * mean_of(rows[r], n, 0, f_flat16), 100.0 * mean_of(rows[r], n, 0, f_flat64),
                mean_of(rows[r], n, 0, f_left), 100.0 * mean_of(rows[r], n, 0, f_clip));
    }
    fprintf(md, "\nMotion is the mean absolute channel difference from the previous frame. ");
    fprintf(md, "A hold is a frame under 1 level of that difference. ");
    fprintf(md, "Clipped samples sit on 0 or 255 after the decoder's RGB conversion.\n\n");
    fprintf(md, "Cut frames (1080p index): ");
    if (!nc[0]) fprintf(md, "none");
    for (int i = 0; i < nc[0]; i++) fprintf(md, "%s%d", i ? ", " : "", cuts[0][i]);
    fprintf(md, ".\n\n");
    if (!cuts_powered)
        fprintf(md, "Fewer than 3 cuts at 1080p, so cut agreement is reported and is not a pass/fail gate on this window.\n\n");
    fprintf(md, "Per-frame series: `series.csv`. Machine-readable summary: `telemetry.json`.\n");
    fclose(md);

    fprintf(stderr, "frames=%d cuts1080=%d\n", n, nc[0]);
    free(cur);
    free(prev);
    return 0;
}
