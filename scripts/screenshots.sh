#!/bin/sh
# README screenshots (800x600) of tc's main screens into screenshots/ (Linux; needs what ui_shot.sh needs).
# usage: scripts/screenshots.sh [panel|editor|log|sqlite|ncdu|top|rename|find|sync]   (no argument: all)
set -e
cd "$(dirname "$0")/.."
mkdir -p screenshots
# clean config per shot (same panels, sort and zoom on every run); shots run in parallel
cfg=$(mktemp -d)
trap 'rm -rf "$cfg"' EXIT
export TC_SHOT_SIZE=800x600
want=${1:-all}
case $want in all | panel | editor | log | sqlite | ncdu | top | rename | find | sync) ;; *)
  echo "unknown screenshot: $want" >&2
  exit 1
  ;;
esac
w1="wait 1"
# log4j-style sample for the log viewer shot (tmp/ is git-ignored)
mkdir -p tmp
cat >tmp/log4j.log <<'LOG'
2025-12-17 09:14:02,118 INFO  [main] org.example.shop.Application - Starting ShopService v2.4.1 on build-07 with PID 4211
2025-12-17 09:14:02,342 DEBUG [main] org.example.shop.config.AppConfig - Loaded 42 properties from application.yml
2025-12-17 09:14:03,005 INFO  [main] org.example.shop.db.DataSourceFactory - HikariPool-1 - Starting...
2025-12-17 09:14:03,611 INFO  [main] org.example.shop.db.DataSourceFactory - HikariPool-1 - Start completed.
2025-12-17 09:14:04,217 INFO  [main] org.example.shop.web.HttpServer - Listening on http://0.0.0.0:8080
2025-12-17 09:14:04,220 INFO  [main] org.example.shop.Application - Started ShopService in 2.4 seconds
2025-12-17 09:15:11,734 DEBUG [http-nio-8080-exec-1] org.example.shop.web.OrderController - GET /orders/1042
2025-12-17 09:15:11,802 TRACE [http-nio-8080-exec-1] org.example.shop.db.OrderRepository - SELECT * FROM orders WHERE id = 1042
2025-12-17 09:15:12,019 INFO  [http-nio-8080-exec-2] org.example.shop.web.OrderController - POST /orders created order 1043
2025-12-17 09:15:12,455 WARN  [http-nio-8080-exec-3] org.example.shop.payment.PaymentClient - Slow response from payment gateway: 1873 ms
2025-12-17 09:15:13,901 INFO  [scheduler-1] org.example.shop.jobs.StockSync - Synced 318 items from warehouse
2025-12-17 09:16:40,377 WARN  [http-nio-8080-exec-4] org.example.shop.auth.TokenFilter - Expired token for user alice
2025-12-17 09:16:58,064 ERROR [http-nio-8080-exec-5] org.example.shop.payment.PaymentClient - Payment failed for order 1044
2025-12-17 09:16:58,065 ERROR [http-nio-8080-exec-5] org.example.shop.web.ErrorHandler - java.net.SocketTimeoutException: Read timed out
2025-12-17 09:16:58,066 DEBUG [http-nio-8080-exec-5] org.example.shop.payment.RetryPolicy - Retry 1 of 3 in 500 ms
2025-12-17 09:16:58,612 INFO  [http-nio-8080-exec-5] org.example.shop.payment.PaymentClient - Payment accepted for order 1044
2025-12-17 09:18:00,000 INFO  [scheduler-1] org.example.shop.jobs.StockSync - Synced 12 items from warehouse
2025-12-17 09:18:21,930 WARN  [db-housekeeper] org.example.shop.db.DataSourceFactory - HikariPool-1 - Connection is not available, waiting
2025-12-17 09:18:22,104 INFO  [http-nio-8080-exec-6] org.example.shop.web.OrderController - GET /orders?status=open (24 results)
2025-12-17 09:19:47,288 ERROR [scheduler-2] org.example.shop.jobs.ReportJob - Daily report failed: disk quota exceeded
2025-12-17 09:19:47,290 FATAL [scheduler-2] org.example.shop.jobs.ReportJob - Report storage unavailable, job disabled
2025-12-17 09:20:05,511 INFO  [http-nio-8080-exec-7] org.example.shop.web.HealthController - GET /health 200
2025-12-17 09:21:33,842 DEBUG [http-nio-8080-exec-8] org.example.shop.cache.ProductCache - Cache hit ratio 0.93 (1204 entries)
2025-12-17 09:22:10,019 INFO  [main] org.example.shop.Application - Received SIGTERM, shutting down gracefully
2025-12-17 09:22:10,377 INFO  [main] org.example.shop.db.DataSourceFactory - HikariPool-1 - Shutdown completed.
LOG
# shop database for the SQLite browser shot, rebuilt each run (same rows every time)
rm -f tmp/test.sqlite
python3 -I -c '
import sqlite3, sys
c = sqlite3.connect(sys.argv[1])
c.executescript("""
CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT, email TEXT, city TEXT);
CREATE TABLE products(id INTEGER PRIMARY KEY, name TEXT, price REAL, stock INTEGER);
CREATE TABLE orders(id INTEGER PRIMARY KEY, customer_id INTEGER, product TEXT, qty INTEGER,
  price REAL, status TEXT, note TEXT, created TEXT);
CREATE VIEW open_orders AS SELECT * FROM orders WHERE status = \x27open\x27;
""")
names = ["alice", "bob", "carol", "dave", "erin", "frank", "grace", "heidi", "ivan", "judy", "mallory", "oscar"]
cities = ["Berlin", "Hamburg", "Munich", "Cologne", "Leipzig", "Bremen"]
for i, n in enumerate(names, 1):
    c.execute("INSERT INTO customers VALUES (?,?,?,?)", (i, n.title(), n + "@example.org", cities[i % 6]))
prods = [("Keyboard", 49.9), ("Mouse", 19.5), ("Monitor 27in", 289.0), ("USB-C Hub", 34.99), ("Headset", 79.0), ("Webcam", 59.95)]
for i, (n, p) in enumerate(prods, 1):
    c.execute("INSERT INTO products VALUES (?,?,?,?)", (i, n, p, (i * 37) % 120))
status = ["shipped", "open", "paid", "shipped", "cancelled"]
notes = [None, "gift wrap", None, "leave at door\nring twice", None, "express"]
for i in range(1, 41):
    n, p = prods[i % 6]
    q = 1 + i % 3
    c.execute("INSERT INTO orders VALUES (?,?,?,?,?,?,?,?)",
              (1000 + i, 1 + (i * 5) % 12, n, q, round(p * q, 2), status[i % 5],
               notes[i % 6], "2025-12-%02d %02d:%02d" % (1 + i % 17, 8 + i % 10, (i * 7) % 60)))
c.commit()
' tmp/test.sqlite
# one tc run per screenshot, each in its own Xvfb; steps are word-split (no spaces inside "type")
# never F10 in the panel view (quits) and never Enter in multi-rename (renames)
pids=""
n=100
shot() {
  name=$1
  [ "$want" = all ] || [ "$want" = "$name" ] || return 0
  shift
  mkdir "$cfg/$name"
  n=$((n + 1))
  TC_SHOT_DISPLAY=$n XDG_CONFIG_HOME="$cfg/$name" scripts/ui_shot.sh "key Tab" "type scripts" "key Return" "key Tab" "$@" \
    "shot screenshots/$name.png" &
  pids="$pids $!"
}
shot panel
shot editor "type readme" "key F4" "$w1"
shot log "type tmp" "key Return" "$w1" "type log4j" "key F3" "$w1"
# SQLite browser: Enter on the file, Down to orders, Enter shows its rows
shot sqlite "type tmp" "key Return" "$w1" "type test" "key Return" "$w1" "key Down" "key Return" "$w1"
shot ncdu "key ctrl+space" "wait 5"
shot top "key ctrl+p" "wait 3" "key slash" "$w1" "type tc" "$w1" "mousemove 137 372 click 1" "wait 2" "key slash" "$w1"
shot rename "key Tab" "type +" "$w1" "type chk_*.sh" "$w1" "key Return" "$w1" "key ctrl+m" "$w1" "key F4" \
  "type %a_%b" "key Tab" "type %a" "key space" "type -" "key space" "type %b" "$w1"
# find: name mask, then the Content tab
shot find "key ctrl+f" "$w1" "type *.sh" "key F3" "type cargo" "$w1"
# sync: tc against scripts, compared
shot sync "key ctrl+e" "wait 3"
fail=0
for p in $pids; do wait "$p" || fail=1; done
exit $fail
