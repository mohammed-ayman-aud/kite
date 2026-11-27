#include <stdio.h>
int ok(long *q, long row, long col) {
    for (long r = 0; r < row; r++) { long c = q[r]; if (c == col || c - col == row - r || col - c == row - r) return 0; }
    return 1;
}
long solve(long *q, long row, long n) {
    if (row == n) return 1;
    long count = 0;
    for (long col = 0; col < n; col++) if (ok(q, row, col)) { q[row] = col; count += solve(q, row + 1, n); }
    return count;
}
int main(void) { long q[12]; printf("%ld\n", solve(q, 0, 12)); }
