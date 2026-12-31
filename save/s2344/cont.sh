while pgrep -f suite13.sh >/dev/null; do sleep 10; done
kill -CONT -- -3155351; echo CONTINUED; sleep 2
