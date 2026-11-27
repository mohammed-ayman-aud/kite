def ok(q, row, col):
    for r in range(row):
        c = q[r]
        if c == col or c - col == row - r or col - c == row - r: return False
    return True
def solve(q, row, n):
    if row == n: return 1
    count = 0
    for col in range(n):
        if ok(q, row, col): q[row] = col; count += solve(q, row + 1, n)
    return count
print(solve([0] * 12, 0, 12))
