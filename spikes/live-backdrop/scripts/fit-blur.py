import struct, sys
import numpy as np

def load(path):
    d = open(path, 'rb').read()
    off = struct.unpack_from('<I', d, 10)[0]
    w, h = struct.unpack_from('<ii', d, 18)
    row = (w * 3 + 3) // 4 * 4
    a = np.frombuffer(d, dtype=np.uint8, offset=off).reshape(h, row)[:, :w * 3].reshape(h, w, 3)
    return a[::-1, :, ::-1].astype(np.float64)  # top-down RGB

src = load(sys.argv[1])
cln = load(sys.argv[2])
y = int(sys.argv[3]) if len(sys.argv) > 3 else 30
x0, x1 = 1100, 1470  # inside the stage, away from its edges
s = src[y, x0:x1]
c = cln[y]
best = None
for sigma in [1, 2, 3, 4, 5, 6, 8, 10, 12, 14, 16, 20, 24, 30, 40]:
    r = int(sigma * 4)
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    k /= k.sum()
    pad = np.pad(c, ((r, r), (0, 0)), mode='edge')
    b = np.stack([np.convolve(pad[:, ch], k, mode='valid') for ch in range(3)], axis=1)[x0:x1]
    # best linear gain/offset per channel
    err = 0
    for ch in range(3):
        A = np.vstack([b[:, ch], np.ones(len(b))]).T
        coef, *_ = np.linalg.lstsq(A, s[:, ch], rcond=None)
        err += ((A @ coef - s[:, ch]) ** 2).mean()
    err /= 3
    plain = ((b - s) ** 2).mean()
    print(f'sigma {sigma:3d}: mse with gain/offset {err:8.2f}, plain mse {plain:8.2f}, plain PSNR {10*np.log10(255**2/max(plain,1e-9)):.1f} dB')
    if best is None or err < best[0]:
        best = (err, sigma)
print('best sigma (1D horizontal, row', y, ')', best[1])
