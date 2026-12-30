#!/usr/bin/env python3
"""Shares what is too big for git: the baked Earth, the packed textures and the sounds. `data.txt` lists them in parts, each by its hash, which is also its name in the release `data`.

share.py get              Fetches what is missing, and what is newer there. What was changed here stays as it is. `play.sh` runs this.
share.py put              Uploads the parts that the release lacks, and writes data.txt.
share.py release MESSAGE  Puts the last commit on the main branch of the release's repository, as one commit without the history before it.
"""
import glob, hashlib, json, os, shutil, subprocess as sp, sys, threading, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor

REPO, TAG, PART = "RollingGolem/Orogen-release", "data", 128 << 20
FILES = ["source/earth/" + n for n in ("books", "fine", "maps", "measured", "sheet", "sums", "tree")] + ["assets/**/*.bc", "assets/sound/*.pcm"]
LIST, NOTES = "data.txt", "source/shared.json"
os.chdir(os.path.dirname(os.path.realpath(__file__)))

def run(*a, **k): return sp.run(a, check=True, stdout=sp.PIPE, text=True, **k).stdout.strip()
def listed(text):
    """Each file's parts: hash and bytes."""
    out = {}
    for line in text.splitlines():
        if line and line[0] != "#": h, size, path = line.split(" ", 2); out.setdefault(path, []).append((h, int(size)))
    return out
def hashed(paths, pool):
    """The same for files as they are here."""
    def part(path, at):
        with open(path, "rb") as f: f.seek(at); b = f.read(PART); return hashlib.sha256(b).hexdigest(), len(b)
    made = {p: [pool.submit(part, p, at) for at in range(0, os.path.getsize(p), PART)] for p in paths}
    return {p: [f.result() for f in parts] for p, parts in made.items()}
def stamp(path): s = os.stat(path); return [s.st_size, s.st_mtime_ns]
def notes():
    """What `get` or `put` last knew of each file: its stamp, or null if it was another than the shared one, and the shared parts."""
    try: return json.load(open(NOTES))
    except FileNotFoundError: return {}
def note(known):
    os.makedirs("source", exist_ok=True)
    with open(NOTES + ".new", "w") as f: json.dump(known, f)
    os.replace(NOTES + ".new", NOTES)

def opened(h):
    try: return urllib.request.urlopen(f"https://github.com/{REPO}/releases/download/{TAG}/{h}", timeout=60)
    except urllib.error.HTTPError as e:
        # A private repository opens only to those whom `gh` knows.
        if e.code != 404 or not shutil.which("gh"): raise
        return sp.Popen(["gh", "release", "download", TAG, "-R", REPO, "-p", h, "-O", "-"], stdout=sp.PIPE).stdout

def get():
    want, known = listed(open(LIST).read()), notes()
    with ThreadPoolExecutor(8) as pool:
        for path, parts in hashed([p for p in want if p not in known and os.path.exists(p)], pool).items():
            known[path] = [stamp(path) if parts == want[path] else None, want[path]]
        due = []
        for path, parts in want.items():
            parts = [list(p) for p in parts]
            if os.path.exists(path):
                was, of = known[path]
                if [list(p) for p in of] == parts: continue
                if was != stamp(path): print(f"{path}: a newer one is shared, but this one was changed here and stays. Move it away to get the other."); continue
            due.append((path, parts))
        note(known)
        if not due: return
        total, done, lock, began = sum(s for _, parts in due for _, s in parts), 0, threading.Lock(), time.time()
        need = total + (1 << 30)
        if shutil.disk_usage(".").free < need: sys.exit(f"This needs {need / 1e9:.1f} GB of room.")
        def told(n):
            nonlocal done
            with lock:
                done += n
                print(f"\r{done / 1e9:6.2f} of {total / 1e9:.2f} GB, {done / 1e6 / (time.time() - began):.0f} MB/s ", end="", file=sys.stderr, flush=True)
        def fetch(to, at, h, size):
            # A part that an earlier try brought is there already.
            with open(to, "r+b") as f:
                f.seek(at)
                if hashlib.sha256(f.read(size)).hexdigest() == h: return told(size)
                for left in range(4, -1, -1):
                    f.seek(at); got, sha = 0, hashlib.sha256()
                    try:
                        with opened(h) as r:
                            while b := r.read(1 << 20): f.write(b); sha.update(b); got += len(b); told(len(b))
                        if sha.hexdigest() == h: return
                        why = "it came damaged"
                    except OSError as e: why = e
                    told(-got)
                    if not left: raise SystemExit(f"\n{to}: {why}. Run it again to go on.")
                    time.sleep(2)
        files = []
        for path, parts in due:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path + ".new", "ab") as f: f.truncate(sum(s for _, s in parts))
            files.append((path, parts, [pool.submit(fetch, path + ".new", k * PART, *p) for k, p in enumerate(parts)]))
        try:
            for path, parts, jobs in files:
                for j in jobs: j.result()
                # The program takes a list that is newer than `tree` for one that was edited.
                os.utime(path + ".new"); os.replace(path + ".new", path)
                known[path] = [stamp(path), parts]; note(known)
        except BaseException: pool.shutdown(cancel_futures=True); raise
        print(file=sys.stderr)

def there():
    """Hashes of the parts that the release has, as GitHub found them."""
    said = run("gh", "api", "--paginate", f"repos/{REPO}/releases/tags/{TAG}", "-q", ".id")
    said = run("gh", "api", "--paginate", f"repos/{REPO}/releases/{said}/assets?per_page=100", "-q", '.[] | select(.state == "uploaded") | .name + " " + (.digest // "")')
    return {n for n, d in (l.split(" ") for l in said.splitlines()) if d == f"sha256:{n}"}
def put():
    paths = sorted(p for f in FILES for p in glob.glob(f, recursive=True) or sys.exit(f"{f} is missing"))
    with ThreadPoolExecutor(8) as pool: have = hashed(paths, pool)
    known, has = {p: [stamp(p), parts] for p, parts in have.items()}, there()
    with open(LIST, "w") as f:
        f.write("# The big files, which share.py brings: hash and bytes of each part, and the file.\n")
        f.writelines(f"{h} {s} {p}\n" for p, parts in have.items() for h, s in parts)
    due = {h: (p, k * PART, s) for p, parts in have.items() for k, (h, s) in enumerate(parts) if h not in has}
    print(f"{len(due)} parts to upload, {sum(s for _, _, s in due.values()) / 1e9:.2f} GB", flush=True)
    os.makedirs("target/share", exist_ok=True)
    def upload(h, path, at, size):
        to = f"target/share/{h}"
        with open(path, "rb") as f, open(to, "wb") as o: f.seek(at); o.write(f.read(size))
        try:
            for left in range(3, -1, -1):
                r = sp.run(["gh", "release", "upload", TAG, to, "-R", REPO, "--clobber"], stderr=sp.PIPE, text=True)
                if not r.returncode: break
                if not left: raise SystemExit(f"{path}: {r.stderr}")
                time.sleep(5)
        finally: os.remove(to)
        print(f"{path} from {at / 1e9:.2f} GB", flush=True)
    with ThreadPoolExecutor(4) as pool: list(pool.map(lambda d: upload(d[0], *d[1]), due.items()))
    if lost := [h for parts in have.values() for h, _ in parts if h not in there()]: sys.exit(f"The release lacks {len(lost)} parts. Run it again.")
    note(known)

def release(message):
    if run("git", "status", "--porcelain"): sys.exit("Commit first.")
    if lost := {h for parts in listed(open(LIST).read()).values() for h, _ in parts} - there(): sys.exit(f"The release lacks {len(lost)} parts of {LIST}: share.py put")
    url = f"https://github.com/{REPO}.git"
    run("git", "fetch", "-q", url, "main")
    name, number = run("gh", "api", "user", "-q", '.login + " " + (.id | tostring)').split()
    who = {f"GIT_{r}_{k}": v for r in ("AUTHOR", "COMMITTER") for k, v in (("NAME", name), ("EMAIL", f"{number}+{name}@users.noreply.github.com"))}
    made = run("git", "commit-tree", "HEAD^{tree}", "-p", "FETCH_HEAD", "-m", message, env=os.environ | who)
    run("git", "push", "-q", url, f"{made}:refs/heads/main")
    print(f"https://github.com/{REPO}/commit/{made}")

if __name__ == "__main__":
    match sys.argv[1:]:
        case ["get"]: get()
        case ["put"]: put()
        case ["release", message]: release(message)
        case _: sys.exit(__doc__)
