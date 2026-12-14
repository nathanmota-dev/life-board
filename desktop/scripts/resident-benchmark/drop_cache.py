"""drop_cache.py <path...>: drops the page cache of these files only (no root needed)."""
import os, pathlib, sys
for root in map(pathlib.Path, sys.argv[1:]):
    for path in [root] if root.is_file() else [p for p in root.rglob("*") if p.is_file() and not p.is_symlink()]:
        try:
            fd = os.open(path, os.O_RDONLY)
            os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            os.close(fd)
        except OSError:
            pass
