#include <stdio.h>
#include <stdlib.h>
long sieve(long n) {
    long *comp = calloc(n + 1, sizeof(long)), count = 0;
    for (long i = 2; i <= n; i++)
        if (!comp[i]) { count++; for (long j = i * i; j <= n; j += i) comp[j] = 1; }
    free(comp);
    return count;
}
int main(void) { long t = 0; for (int r = 0; r < 10; r++) t += sieve(5000000); printf("%ld\n", t); }
