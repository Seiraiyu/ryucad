import subprocess,json,os,sys,tempfile,shutil,glob
CAD,EDA=os.path.abspath(sys.argv[1]),os.path.abspath(sys.argv[2])
def go(cmd,cwd,env,inp=None):
    p=subprocess.run(cmd,cwd=cwd,env=env,capture_output=True,text=True,input=inp,timeout=120)
    return p.returncode,p.stdout+p.stderr
SEC=["S3CRETbase","S3CRETours","S3CRETtheirs","S3CRETx"]
def leak(tag,out):
    hit=[s for s in SEC if s in out]
    if hit:
        for l in out.replace('\\n','\n').splitlines():
            if any(s in l for s in SEC): print("   LEAK",tag,hit,"::",l[:260]); break
    else: print("   ok  ",tag)
forms={"ssh":"ssh://git:%s@h.invalid/a.git","web-user":"https://%s@h.invalid/a.git","web-pw":"https://me:%s@h.invalid/a.git","short":"git:%s@h.invalid:a.git","query":"https://h.invalid/a.git?token=%s","web-slash":"https://me:%s/x@h.invalid/a.git"}
for prod,exe in(("ryucad",CAD),("ryueda",EDA)):
  P=prod.upper()
  for mode in("direct","daemon"):
    for name,form in forms.items():
      d=tempfile.mkdtemp(); r=d+"/p"; os.mkdir(r)
      env=dict(os.environ,HOME=d,GIT_CONFIG_GLOBAL=d+"/gc",GIT_SSH_COMMAND="false",PATH=os.path.dirname(exe)+":"+os.environ["PATH"],
         GIT_AUTHOR_NAME="t",GIT_AUTHOR_EMAIL="t@t",GIT_COMMITTER_NAME="t",GIT_COMMITTER_EMAIL="t@t",XDG_RUNTIME_DIR=d)
      for k,v in(("RUN_DIR","run"),("CONFIG_DIR","config"),("CACHE_DIR","cache"),("DEPS_DIR","deps")): env[P+"_"+k]=d+"/"+v
      if mode=="direct": env[P+"_NO_DAEMON"]="1"
      g=lambda *a:go(["git",*a],r,env); c=lambda *a:go([exe,*a],r,env)
      g("init","-q","-b","main"); c("init"); print("==",prod,mode,name,c("git","install")[0])
      m=r+"/"+prod+".json"
      def put(sec,extra=None):
        v=json.load(open(m)); u=form%sec
        if prod=="ryucad": v["dependencies"]={"1"*32:{"name":"lib","path":"","url":u}}; v["format"]=max(v["format"],v["format"])
        else: v["format"]=3; v["libraries"]={"lib":{"path":"","project":"1"*32,"url":u}}
        open(m,"w").write(json.dumps(v,indent=2)+"\n")
      put("S3CRETbase"); g("add","-A"); print(g("commit","-qm","a"))
      g("checkout","-qb","t"); put("S3CRETtheirs"); g("commit","-qam","t"); g("checkout","-q","main"); 
      code,o=c("check"); leak("check",o); print("     check codes", sorted(set(x for x in ("dependency_url_credential","dependency_invalid") if x in o)))
      put("S3CRETours"); 
      leak("git diff",g("diff")[1]); leak("prod diff",c("diff")[1])
      g("commit","-qam","o"); leak("git log -p",g("log","-p")[1])
      code,o=g("merge","t"); leak("git merge",o)
      print("     file has conflicts:", '"conflicts"' in open(m).read(), "markers:", "<<<<" in open(m).read())
      for a in(["diff"],["diff","HEAD"],["diff","--ours"],["diff","--theirs"]): leak("merging git "+" ".join(a),g(*a)[1])
      leak("textconv",c("git","textconv",m)[1])
      leak("merge status",c("merge","status")[1]); leak("hook",c("merge","status","--hook")[1]); leak("check merging",c("check")[1]); leak("doctor",c("doctor")[1])
      leak("prod diff merging",c("diff")[1]); leak("git commit",g("commit","-qam","x")[1])
      o=c("merge","status")[1]
      try: cid=json.loads(o.splitlines()[0])["result"]["conflicts"][0]["id"]
      except Exception as e: cid=None; print("     no conflict id",o[:300])
      if cid:
        code,o=c("merge","resolve",cid,"--ours"); 
        if code: code,o=c("merge","resolve",cid,"--ours"); print("     resolve",code,o[:200])
        leak("resolve",o); t=open(m).read(); print("     kept ours:", "S3CRETours" in t, "***" in t)
      leak("activity",c("activity")[1]); leak("log", c("git","log")[1])
      if prod=="ryucad":
        for a in(["deps","list"],["deps","outdated"],["deps","remove","lib"],["activity"],["undo"],["deps","list"],["deps","fetch"]): leak(" ".join(a),c(*a)[1])
      else:
        for a in(["lib","list"],["lib","outdated"],["lib","remove","lib"],["activity"],["undo"],["lib","list"],["lib","fetch"]): leak(" ".join(a),c(*a)[1])
      c("daemon","stop")
      for f in glob.glob(d+"/run/*")+glob.glob(d+"/run/**/*.log",recursive=True):
        if os.path.isfile(f): leak("file "+os.path.basename(f),open(f,errors="replace").read())
      shutil.rmtree(d,ignore_errors=True)
# forms table
urls=["https://me:S3CRETx@h.invalid/l.git","HTTPS://me:S3CRETx@h.invalid/l.git","https://me:S3CRETx@[::1]:1/l.git","ftp://me:S3CRETx@h.invalid/l","git+ssh://me:S3CRETx@h.invalid/l","ssh+git://me:S3CRETx@h/l","git://me:S3CRETx@h.invalid/l",
 "me:S3CRETx@h.invalid:l.git","me:S3CRETx@[::1]:l.git","me:S3CRETx@h.invalid/l.git","me:S3CRETx/y@h.invalid:l.git","me:S3CRETx\\y@h.invalid:l.git","me:S3CRETx:y@h.invalid:l.git",":S3CRETx@h.invalid:l.git","me:@h.invalid:l.git",
 "ssh://me%3AS3CRETx@h.invalid/l","https://me%3AS3CRETx@h.invalid/l"," https://me:S3CRETx@h.invalid/l","https://h.invalid/l.git?access_token=S3CRETx","https://:S3CRETx@h.invalid/l","https:/me:S3CRETx@h.invalid/l","https:me:S3CRETx@h.invalid/l","https:///me:S3CRETx@h.invalid/l",
 # sound
 "git@h.invalid:l.git","first.last@h.invalid:l.git","ssh://first.last@h.invalid:22/l.git","ssh://git@[::1]:2/l.git","git@[::1]:l.git","[::1]:l.git","[git@::1]:l.git","ssh://[::1]:2/x@y:z.git","https://first.last@127.0.0.1:1/l.git","http://[::1]:1/a@b/l.git","http://127.0.0.1:1/x/@scope/l.git","http://127.0.0.1:1/x:y@z/l.git","h.invalid:a@b/l.git","h.invalid:team@x:l.git","DOM\\user@h.invalid:l.git","user%40corp.com@h.invalid:l.git","ssh://user@corp.com@h.invalid/l","C:\\git\\a@b:c","C:/git/a@b:c","\\\\srv\\share\\a@b","\\\\?\\C:\\git\\a","/srv/git/a:b@c:d","file:///srv/a:b@c","file:///C:/git/me:x@y","file://srv/share/a:b@c","http://127.0.0.1:1/~me/l.git","https://127.0.0.1:/l.git","http://h.invalid:1/a?ref=x@y:z"]
for prod,exe,cmd in(("ryucad",CAD,lambda u:["deps","add","--",u]),("ryueda",EDA,lambda u:["lib","add","parts","--url="+u])):
  print("## forms",prod)
  d=tempfile.mkdtemp(); env=dict(os.environ,HOME=d,GIT_SSH_COMMAND="false"); P=prod.upper(); env[P+"_NO_DAEMON"]="1"; env[P+"_DEPS_DIR"]=d+"/deps"; env[P+"_CONFIG_DIR"]=d+"/c"; env[P+"_CACHE_DIR"]=d+"/k"
  go([exe,"init"],d,env)
  for u in urls:
    code,o=go([exe,*cmd(u)],d,env)
    try:
      j=json.loads([l for l in o.splitlines() if l.startswith("{")][-1]); e=j.get("error",{}); s=e.get("code","ok")+" | "+e.get("message","")[:90]
    except Exception: s="?? "+o[:150]
    print(("LEAK " if "S3CRETx" in o else "     ")+f"{u!r:62} {code} {s}")
