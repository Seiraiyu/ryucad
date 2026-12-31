# saves scripts, seed lists and results to scratch/2544-judging
. /tmp/s2344/env.sh; cd /tmp/scr-2353 || exit 1; K=~/s2344-keep
[ "$(git branch --show-current)" = scratch/2544-judging ] || git switch -q -c scratch/2544-judging || exit 1
mkdir -p save/cw1; tar -C $K --exclude=./a13-orig --exclude=./logs --exclude=./o --exclude=./n -cf - . | tar -C save/cw1 -xf - || exit 1
git add save/cw1; git commit -qm "Scratch: #2544's judging on cox-worker-1, results so far

Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>"; git push -q origin scratch/2544-judging; git status -sb | head -3; git log -1 --format='%H %an <%ae>'
