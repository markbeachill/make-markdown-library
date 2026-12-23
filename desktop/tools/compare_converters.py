"""Compare markdown converters. usage: compare.py SOURCE WORK  (SOURCE is only ever read)"""
import sys,os,time,json,hashlib,zipfile,subprocess,threading,queue,re,collections,statistics,io
DOC={".pdf",".docx",".doc",".pptx",".ppt",".xlsx",".xls",".odt",".html",".htm",".epub",".csv",".txt",".rtf"}
IMG={".jpg",".jpeg",".png"}
LIMIT=120
TOOLS={"markitdown":DOC,"xberg":DOC,"xberg-ocr":{".pdf"}|IMG,"liteparse":{".pdf"},"liteparse-ocr":{".pdf"}|IMG}
def worker(tool):
    if tool=="markitdown":
        from markitdown import MarkItDown; m=MarkItDown(); f=lambda p:m.convert(p).text_content
    elif tool.startswith("liteparse"):
        from liteparse import LiteParse
        m=LiteParse(output_format="markdown",quiet=True,ocr_enabled=tool.endswith("ocr")); f=lambda p:m.parse(p).text
    else:
        import xberg,asyncio,inspect
        c=xberg.ExtractionConfig(output_format="markdown",use_cache=False,disable_ocr=not tool.endswith("ocr"))
        def f(p):
            async def g():
                r=xberg.extract(xberg.ExtractInput(kind="uri",uri=p),c)
                return await r if inspect.isawaitable(r) else r
            return asyncio.run(g()).results[0].content
    out=os.fdopen(os.dup(1),"w",encoding="utf-8"); os.dup2(2,1)
    out.write("READY\n");out.flush()
    for line in io.TextIOWrapper(sys.stdin.buffer,encoding="utf-8"):
        j=json.loads(line);t=time.perf_counter()
        try:
            s=f(j["p"]) or "";e=""
        except BaseException as x: s="";e=f"{type(x).__name__}: {x}"[:160]
        dt=time.perf_counter()-t
        with open(j["o"],"w",encoding="utf-8",errors="replace") as h:h.write(s)
        out.write(json.dumps({"t":dt,"e":e})+"\n");out.flush()
def start(tool,work):
    p=subprocess.Popen([sys.executable,os.path.abspath(__file__),"--worker",tool],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=open(os.path.join(work,tool+".log"),"ab"))
    q=queue.Queue()
    def rd():
        for l in p.stdout:q.put(l)
        q.put(None)
    threading.Thread(target=rd,daemon=True).start()
    if q.get(timeout=300) is None: raise SystemExit(tool+" did not start, see its .log")
    return p,q
def words(s): return collections.Counter(re.findall(r"\w{3,}",s.lower()))
def main(src,work):
    os.makedirs(work,exist_ok=True);z=os.path.join(work,"unzipped");os.makedirs(z,exist_ok=True)
    files=[];seen=set();dup=0;cloud=0;badzip=0
    def add(data,path,origin):
        nonlocal dup
        h=hashlib.sha256(data).hexdigest()
        if h in seen: dup+=1;return
        seen.add(h);files.append((path,origin,os.path.splitext(path)[1].lower(),len(data)))
    def unzip(fh,label,depth=0):
        nonlocal badzip
        try: a=zipfile.ZipFile(fh)
        except Exception: badzip+=1;return
        for i in a.infolist():
            e=os.path.splitext(i.filename)[1].lower()
            if i.is_dir() or i.file_size>300e6: continue
            if e==".zip" and depth<3: unzip(io.BytesIO(a.read(i)),label,depth+1)
            elif e in DOC|IMG:
                d=a.read(i);p=os.path.join(z,hashlib.sha256(d).hexdigest()[:16]+e)
                if not os.path.exists(p): open(p,"wb").write(d)
                add(d,p,"zip")
    for r,_,fs in os.walk(src):
        for n in sorted(fs):
            p=os.path.join(r,n);e=os.path.splitext(n)[1].lower()
            if getattr(os.stat(p),"st_file_attributes",0)&0x400000: cloud+=1;continue  # online-only
            if e==".zip": unzip(p,n)
            elif e in DOC|IMG: add(open(p,"rb").read(),p,"loose")
    res={}
    for tool,exts in TOOLS.items():
        od=os.path.join(work,"out",tool);os.makedirs(od,exist_ok=True);p,q=start(tool,work)
        for k,(path,_,e,_) in enumerate(files):
            if e not in exts: continue
            o=os.path.join(od,f"{k:04d}{e}.md")
            p.stdin.write((json.dumps({"p":path,"o":o})+"\n").encode());p.stdin.flush()
            try: l=q.get(timeout=LIMIT); r=json.loads(l) if l else {"t":0,"e":"CRASH"}
            except queue.Empty: r={"t":LIMIT,"e":"TIMEOUT"}
            if r["e"] in("CRASH","TIMEOUT"): p.kill();p,q=start(tool,work)
            s=open(o,encoding="utf-8").read() if os.path.exists(o) and not r["e"] else ""
            r.update(s=s,chars=len(s.strip()));res[tool,k]=r
        p.stdin.close();print("finished",tool,flush=True)
    print(f"files {len(files)} (loose {sum(f[1]=='loose' for f in files)}) duplicates {dup} online-only skipped {cloud} bad zips {badzip}")
    print("\nTYPE TOOL files failed empty(<20 chars) total_s median_s max_s chars badchars headings tablerows")
    for e in sorted({f[2] for f in files}):
        for tool in TOOLS:
            R=[res[tool,k] for k,f in enumerate(files) if f[2]==e and (tool,k) in res]
            if R: print(e,tool,len(R),sum(bool(r["e"]) for r in R),sum(not r["e"] and r["chars"]<20 for r in R),*(round(x,2) for x in(sum(r["t"] for r in R),statistics.median(r["t"] for r in R),max(r["t"] for r in R))),sum(r["chars"] for r in R),sum(r["s"].count("\ufffd") for r in R),sum(len(re.findall(r"(?m)^#{1,6} ",r["s"])) for r in R),sum(len(re.findall(r"(?m)^\|",r["s"])) for r in R))
    print("\nWORD RECALL: share of A's words also found by B (files where A has 50+ words)")
    W={k:words(r["s"]) for k,r in res.items()};low=[]
    for a,b in [("markitdown","xberg"),("xberg","markitdown"),("liteparse","xberg"),("xberg","liteparse"),("markitdown","liteparse"),("liteparse-ocr","xberg-ocr"),("xberg-ocr","liteparse-ocr")]:
        by=collections.defaultdict(list)
        for k,f in enumerate(files):
            A,B=W.get((a,k)),W.get((b,k))
            if A and B is not None and sum(A.values())>=50:
                v=sum((A&B).values())/sum(A.values());by[f[2]].append(v)
                if v<.85: low.append((round(v,2),a,b,k,f[2],sum(A.values()),sum(B.values())))
        for e,v in sorted(by.items()): print(e,f"{a} -> {b}: n={len(v)} mean={statistics.mean(v):.3f} min={min(v):.3f} below85%={sum(x<.85 for x in v)}")
    print("\nLOWEST (recall, A, B, file number, type, words A, words B)");[print(*x) for x in sorted(low)[:40]]
    print("\nERRORS by type");[print(n,*k) for k,n in collections.Counter((files[k][2],t,r["e"].split(":")[0]) for (t,k),r in res.items() if r["e"]).most_common(30)]
    json.dump([dict(n=k,path=f[0],origin=f[1],size=f[3]) for k,f in enumerate(files)],open(os.path.join(work,"filelist.json"),"w"),indent=1)
if sys.argv[1]=="--worker": worker(sys.argv[2])
else: main(sys.argv[1],sys.argv[2])
