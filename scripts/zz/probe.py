"""Scratch: a small file written again every 40 ms, as the write lock's is, and how long each took. probe.py <file> <log>"""
import sys, time
log = open(sys.argv[2], 'w', buffering=1)
while True:
    a = time.time_ns()
    with open(sys.argv[1], 'w') as f: f.write('{"pid":1,"method":"probe"}')
    log.write(f"{a // 1000} {time.time_ns() // 1000}\n")
    time.sleep(0.04)
