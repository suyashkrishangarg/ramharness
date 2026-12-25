# Says so when a pipe hides that its first program failed: `make | tail -5`
# ends with 0 whatever make did. The script itself notices nothing of this:
# its exit codes, PIPESTATUS and $_ stay what they are. Runs in bash 3.2 too.
# Named only when the text of the script shows that it was the first program.
__ramh_hid=() __ramh_ran=() __ramh_n=0 __ramh_s=()
__ramh_pipe() {
  local n=${#__ramh_s[@]} code=${__ramh_s[0]} c h
  [ "${__ramh_s[n-1]}" = 0 ] && [ "$code" != 0 ] && [ "$code" != 141 ] && [ ${#__ramh_hid[@]} -lt 3 ] || return 0
  c=${__ramh_ran[(__ramh_n+32-n)%32]:-}
  case "${__ramh// /}" in *"${c// /}|"*) ;; *) c= ;; esac
  [ -n "$c" ] || [ ${#__ramh_hid[@]} = 0 ] || return 0
  # 1 is an answer from these, not a failure.
  case "$code ${c%% *}" in "1 "|1\ grep|1\ egrep|1\ rg|1\ diff|1\ cmp|1\ find|1\ ls|1\ which|1\ pgrep|1\ ps|1\ test|1\ type|1\ command|1\ lsof) return 0 ;; esac
  c=${c% 2>&1}; c=${c//$'\n'/ }; [ ${#c} -gt 90 ] && c="${c:0:90}..."
  h="${c:-the first program of a pipe} ended with $code"
  case "${__ramh_hid[*]:-}" in *"$h"*) ;; *) __ramh_hid+=("$h") ;; esac
  return 0
}
__ramh_keep() { return $?; }
__ramh_say() {
  [ ${#__ramh_hid[@]} -gt 0 ] || return 0
  printf '\n[%s; the pipe hid it]' "${__ramh_hid[@]}"
  [ "$SECONDS" -ge 10 ] && printf '\n[To read other parts of its output, write it to a file once instead of running it again]'
  printf '\n'
}
trap '__ramh_s=("${PIPESTATUS[@]}") __ramh_u=$_; [[ -z ${__ramh_s[1]:-} ]] || __ramh_pipe; __ramh_ran[__ramh_n++%32]=$BASH_COMMAND; : "$__ramh_u"' DEBUG
