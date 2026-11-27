def sieve(n):
    comp = [0] * (n + 1); count = 0
    for i in range(2, n + 1):
        if not comp[i]:
            count += 1
            for j in range(i * i, n + 1, i): comp[j] = 1
    return count
print(sum(sieve(5000000) for _ in range(10)))
