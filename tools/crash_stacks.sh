#!/bin/bash
# Probe only: runs the app's unit tests under gdb, five times, every other program as it is.
case "$(basename "$1")" in ddc_app-*) ;; *) exec "$@" ;; esac
command -v gdb > /dev/null || sudo apt-get install -y -qq gdb > /dev/null
for k in 1 2 3 4 5; do
  echo "CRASH-PROBE run $k"
  gdb -q -batch -return-child-result -ex "set pagination off" -ex "set print thread-events off" \
    -ex "handle SIGPIPE nostop noprint pass" -ex run -ex "info sharedlibrary sqlite" -ex "bt 60" \
    -ex "info registers rip rdi rsi" -ex "x/6i \$rip" -ex "thread apply all bt 30" --args "$@"
  code=$?
  [ $code -eq 0 ] || exit $code
done
