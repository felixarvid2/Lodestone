"""Review a run of `tasks.py` in a web browser, and check runs against the M6 exit test.

`review.py page RUN` writes RUN/review.html: the pictures and the outcome of every site, with the
question that needs a person, whether the site is usable. The page saves what was answered as a
CSV; put it in RUN as `reviewed.csv`. `review.py check RUN RUN` says whether gate 2 passes over two
such runs, and what they say of gate 3 (docs/M6_EXIT_TEST.md). Nothing here loads a site.
"""
import argparse
import csv
import datetime
import html
import json
from pathlib import Path
import sys

NEEDED, SITES, DAYS = 40, 50, 7
# What "responsive" and "no hang" are in the exit test, in milliseconds.
ANSWER, HANG = 200, 5000

PAGE = """<!DOCTYPE html><html lang=en><meta charset=utf-8><title>Review of @DATE@</title>
<style>
:root{color-scheme:light dark;font:15px/1.45 system-ui,sans-serif}
body{margin:0 auto;max-width:1240px;padding:0 16px 80px}
header{position:sticky;top:0;background:Canvas;border-bottom:1px solid #8886;padding:12px 0;z-index:1;
display:flex;gap:16px;align-items:center;flex-wrap:wrap}
h1{font-size:18px;margin:0}h2{font-size:16px;margin:0 0 4px}
section{padding:20px 0;border-bottom:1px solid #8884;scroll-margin-top:64px}
.shots{display:grid;grid-template-columns:1fr 1fr;gap:12px;margin:10px 0}
.shots img{width:100%;border:1px solid #8886;display:block}
.failed{color:#c22}label{margin-right:14px}input[type=text]{width:min(520px,90%);font:inherit;padding:4px}
button{font:inherit;padding:6px 14px}
</style>
<header><h1>Review of @DATE@</h1><span id=count></span><button id=next>Next open one</button>
<button id=save>Save reviewed.csv</button></header>
<p>A site is <b>usable</b> when its main content is readable in the first view, its task was done with a
result that shows, nothing covers the main content, and it answered in time. A question about cookies
that the task closes does not count against it. Revision: <code>@REVISION@</code>.</p>
<main id=sites></main>
<script type=application/json id=data>@DATA@</script>
<script>
const {fields,rows,key}=JSON.parse(document.getElementById('data').textContent);
const kept=JSON.parse(localStorage.getItem(key)||'{}'),main=document.getElementById('sites');
const add=(to,tag,text,set={})=>{const e=to.appendChild(document.createElement(tag));
  if(text)e.textContent=text;return Object.assign(e,set)};
function count(){const done=rows.filter(r=>r.usable),yes=done.filter(r=>r.usable==='yes').length;
  document.getElementById('count').textContent=
    `${done.length} of ${rows.length} reviewed, ${yes} usable (@NEEDED@ needed)`;
  localStorage.setItem(key,JSON.stringify(Object.fromEntries(rows.map(r=>[r.id,
    {first_view:r.first_view,usable:r.usable,reason:r.reason}]))))}
for(const r of rows){Object.assign(r,kept[r.id]);
  const s=add(main,'section','',{id:'s'+r.id});add(s,'h2',`${r.id} ${r.url}`);add(s,'div',r.task);
  add(s,'div',r.failed_step?`Not done: ${r.failed_step}`:
    `Task done. 95 % of answers within ${r.answer_p95_ms} ms, the longest ${r.longest_ms} ms.`,
    {className:r.failed_step?'failed':''});
  const shots=add(s,'div','',{className:'shots'});
  for(const [name,what] of [['first','First view'],['last','After the task']]){
    const f=add(shots,'figure','',{style:'margin:0'});add(f,'figcaption',what);
    const a=add(f,'a','',{href:`${r.id}-${name}.png`,target:'_blank'});
    add(a,'img','',{src:a.href,loading:'lazy',alt:what})}
  for(const [field,legend] of [['first_view','First view'],['usable','Usable']]){
    const p=add(s,'p',legend+': ');
    for(const v of field==='usable'?['yes','no']:['readable','not readable']){
      const l=add(p,'label');const i=add(l,'input','',{type:'radio',name:field+r.id,checked:r[field]===v});
      i.onchange=()=>{r[field]=v;count()};l.append(' '+v)}}
  const p=add(s,'p'),t=add(p,'input','',{type:'text',value:r.reason||r.failed_step||'',
    placeholder:'Reason, when it is not usable'});
  r.reason=t.value;t.setAttribute('aria-label','Reason');t.oninput=()=>{r.reason=t.value;count()}}
count();
document.getElementById('next').onclick=()=>{const r=rows.find(r=>!r.usable);
  if(r)document.getElementById('s'+r.id).scrollIntoView()};
document.getElementById('save').onclick=()=>{
  const cell=v=>/[",\\r\\n]/.test(v=String(v??''))?'"'+v.replaceAll('"','""')+'"':v;
  const text=[fields,...rows.map(r=>fields.map(f=>r[f]))].map(l=>l.map(cell).join(',')).join('\\r\\n')+'\\r\\n';
  const a=document.createElement('a');a.href=URL.createObjectURL(new Blob([text],{type:'text/csv'}));
  a.download='reviewed.csv';a.click()};
</script>
"""


def read(path):
    with open(path, newline="") as f:
        return list(csv.DictReader(f))


def about(run):
    """What `tasks.py` wrote of the build, the machine and the day."""
    path = run / "run.json"
    return json.loads(path.read_text()) if path.exists() else {}


def page(run, tasks):
    """The review page of `run`; `tasks` has what each site asks for, by id."""
    rows = read(run / "results.csv")
    fields = list(rows[0]) if rows else []
    info = about(run)
    data = {"fields": fields, "key": f"review {run.resolve()} {info.get('started', '')}",
            "rows": [r | {"task": tasks.get(r["id"], "")} for r in rows]}
    # Nothing a site wrote may end the script element.
    text = json.dumps(data).replace("<", "\\u003c")
    out = PAGE
    for name, value in [("DATE", html.escape(run.resolve().name)), ("NEEDED", str(NEEDED)),
                        ("REVISION", html.escape(str(info.get("revision") or "not recorded"))),
                        ("DATA", text)]:
        out = out.replace(f"@{name}@", value)
    path = run / "review.html"
    path.write_text(out)
    return path


def judge(rows):
    """What one reviewed run says: its usable sites and what is wrong with it."""
    problems = []
    if len({r["id"] for r in rows}) != SITES:
        problems.append(f"{len(rows)} rows, not one for each of the {SITES} sites")
    usable = 0
    for r in rows:
        if r["usable"] not in ("yes", "no"):
            problems.append(f"{r['id']} is not reviewed")
        elif r["usable"] == "no":
            if not r["reason"]:
                problems.append(f"{r['id']} has no reason")
        elif r["task_result"] != "done" or r["first_view"] != "readable":
            problems.append(f"{r['id']} cannot be usable: its task or first view failed")
        elif not r["answer_p95_ms"] or float(r["answer_p95_ms"]) > ANSWER:
            problems.append(f"{r['id']} cannot be usable: it answered in {r['answer_p95_ms']} ms")
        else:
            usable += 1
    return usable, problems


def check(runs):
    """Lines about gates 2 and 3 over `runs` (day, revision, rows), and whether they pass."""
    lines, good = [], True

    def say(ok, text):
        nonlocal good
        good = good and ok
        lines.append(("ok    " if ok else "FAILS ") + text)

    for day, revision, rows in runs:
        usable, problems = judge(rows)
        say(usable >= NEEDED and not problems,
            f"gate 2: {day} has {usable} usable sites of {SITES}, {NEEDED} needed"
            f" ({revision or 'no revision recorded'})")
        lines += [f"        {p}" for p in problems]
        ends = sum(int(r["renderer_ends"] or 0) for r in rows)
        # At most 1 per 100 loads, and a run has 50 at least.
        lines.append(f"      gate 3: {day}: {ends} processes of tabs or frames ended")
        late = [r["id"] for r in rows if float(r["longest_ms"] or 0) > HANG]
        say(not late, f"gate 3: {day}: no answer took over {HANG} ms" if not late else
            f"gate 3: {day}: an answer took over {HANG} ms at {', '.join(late)}")
    ends = sum(int(r["renderer_ends"] or 0) for _, _, rows in runs for r in rows)
    loads = sum(len(rows) for _, _, rows in runs)
    say(ends * 100 <= loads, f"gate 3: {ends} ended processes in {loads} loads, 1 per 100 allowed")
    if len(runs) == 2:
        apart = abs((runs[1][0] - runs[0][0]).days)
        say(apart >= DAYS, f"gate 2: the runs are {apart} days apart, {DAYS} needed")
    return lines, good


def day(run):
    text = about(run).get("started") or run.resolve().name
    return datetime.date.fromisoformat(text[:10])


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=["page", "check"])
    parser.add_argument("run", type=Path, nargs="+", help="a directory tasks.py wrote")
    args = parser.parse_args()
    if args.action == "page":
        from run import SITES as LIST, parse
        tasks = {s["id"]: s["task"] for s in parse(LIST.read_text())}
        for run in args.run:
            print(page(run, tasks))
        return 0
    if len(args.run) > 2:
        parser.error("gate 2 takes two runs")
    runs = []
    for run in args.run:
        path = run / "reviewed.csv"
        if not path.exists():
            parser.error(f"{path} is missing: save it from {run / 'review.html'}")
        runs.append((day(run), about(run).get("revision"), read(path)))
    lines, good = check(runs)
    print("\n".join(lines))
    if len(runs) == 1:
        print("one run: gate 2 needs a second one, at least a week later")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
