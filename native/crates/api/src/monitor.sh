# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Run in a dedicated guest shell. Each input line requests one sample.
export LC_ALL=C
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
storage=root
if [ "${1-}" = vm ]; then
  export PATH="/usr/local/bin:$PATH"
fi
stty -echo 2>/dev/null
os=$(uname -s)
if [ "${1-}" = vm ] && [ "$os" = Linux ]; then
  storage=vm
fi
system=$(uname -sr)
host=$(uname -n)
page=$(getconf PAGESIZE 2>/dev/null || sysctl -n hw.pagesize 2>/dev/null || echo 4096)
hz=$(getconf CLK_TCK 2>/dev/null || echo 100)
linux_processes() {
  for file in /proc/[0-9]*/stat; do
    IFS= read -r stat < "$file" || continue
    pid=${stat%% *}; tail=${stat##*\) }; name=${stat#*\(}; name=${name%\)*}
    set -- $tail
    [ "$#" -ge 22 ] || continue
    uid=?
    while read -r key val rest; do
      if [ "$key" = Uid: ]; then uid=$val; break; fi
    done < "/proc/$pid/status"
    ticks=$((${12} + ${13}))
    printf 'LPROC\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$pid" "$uid" "$ticks" "$((${22} * page))" "$1" "$hz" "${20}" "$name"
  done
}
sample() {
  printf 'SYS\t%s\t%s\n' "$system" "$host"
  uptime | sed 's/^/UP /'
  df -kP | awk -v storage="$storage" '
    NR>1 && ((storage=="vm" && $NF=="/var/lib/docker") ||
      (storage=="root" && ($NF=="/" || $NF=="/data"))) {
      printf "DISK %s %.0f %.0f\n", $NF, $2*1024.0, $3*1024.0
    }'
  if [ "$os" = Linux ]; then
    awk '/^cpu /{print "CPU",$2+$3,$4,$7+$8,$5+$6,$9;exit}' /proc/stat
    awk '/^MemTotal:/{t=$2}/^MemAvailable:/{a=$2}/^MemFree:/{f=$2}END{if(t)print "MEM",t*1024,(t-(a?a:f))*1024}' /proc/meminfo
    awk -F '[: ]+' '/:/{gsub(/^ +/,"");if($1!="lo") print "NET",$1,$2,$10}' /proc/net/dev
    linux_processes | awk -F '\t' 'BEGIN{OFS=FS; while ((getline line < "/etc/passwd")>0){split(line,a,":"); users[a[3]]=a[1]}}{if($3 in users)$3=users[$3];print}'
  else
    case "$os" in
      Darwin) key=hw.memsize ;;
      NetBSD) key=hw.physmem64 ;;
      *) key=hw.physmem ;;
    esac
    total=$(sysctl -n "$key")
    printf 'TOTAL %s\n' "$total"
    if [ "$os" = Darwin ]; then
      top -l 2 -s 1 -n 0 | awk '/CPU usage:/{u=$3;s=$5;i=$7}END{if(i!="") print "PCT",u+0,s+0,0,i+0,0}'
      vm_stat | awk -v p="$page" '/Pages free:|Pages speculative:/{f+=$NF+0}END{print "FREE",f*p}'
    else
      sysctl -n kern.cp_time | tr -cs '0-9' ' ' | awk 'NF>=5{print "CPU",$1+$2,$3+(NF==6?$4:0),$(NF-1),$NF,0}'
      vmstat -s | awk -v p="$page" -v total="$total" -v os="$os" '
        NF==3 && (($2=="pages" && $3=="free") || ($2=="free" && $3=="pages")) {
          free_bytes=$1*p
          if (os=="FreeBSD") {
            if (p>0 && total>0 && free_bytes<=total) printf "MEM %.0f %.0f\n",total,total-free_bytes
          } else print "FREE",free_bytes
        }
        / pages wired( down)?$| wired pages$/{if(!wired++)print "PART wired",$1*p}
        / pages active$| active pages$/{if (!active++ && $0 !~ /inactive/) print "PART active",$1*p}
        / pages inactive$| inactive pages$/{if(!inactive++)print "PART inactive",$1*p}
      '
    fi
    netstat -ibn | awk '/^Name/{for(i=1;i<=NF;i++){if($i=="Ibytes")rx=i;if($i=="Obytes")tx=i} next} rx&&tx&&$1!~/^lo[0-9]|\*$/&&$rx~/^[0-9]+$/&&$tx~/^[0-9]+$/&&!seen[$1]++{print "NET",$1,$rx,$tx}'
    ps -axww -o pid= -o user= -o pcpu= -o rss= -o stat= -o time= -o command= | awk -v sampler="$$" '{if($1==sampler){NF=6;print "PROC",$0,"[unkernel monitor]"}else print "PROC",$0}'
  fi
}
printf '\nUKMON_READY\n'
while IFS= read -r request; do
  printf 'UKMON_BEGIN\n'
  sample 2>/dev/null
  printf 'UKMON_END\n'
done
