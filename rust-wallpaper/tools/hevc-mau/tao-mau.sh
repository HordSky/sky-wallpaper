#!/usr/bin/env bash
# Tạo clip HEVC thử nghiệm (720p/1080p/2K/4K, 60 FPS) đạt yêu cầu của rwp-hevc::Checker, KHÔNG cần bộ mã hóa phần cứng.
# Cần: ffmpeg có libx265 và python3. Các lệnh này đã được chạy thật và cho ra .rwp v3 hợp lệ ở cả 4 độ phân giải.
#
#   ./tao-mau.sh [thư mục ra] [số giây]      (mặc định: ./mau-hevc, 1 giây)
#
# Sau đó:  rwp-pack hevc mau-hevc/hevc_1080p.mp4 1080p.rwp   rồi   rwp-pack info 1080p.rwp
#
# Vì sao phải chỉnh: libx265 khai báo sps/vps_max_dec_pic_buffering_minus1 = 2, còn Checker (theo luồng của bộ mã hóa
# AMD) yêu cầu <= 1. patch_dpb.py đổi đúng trường đó từ 2 xuống 1 (cùng 3 bit ue(v), không làm lệch bitstream).
# Lưu ý: x265 đưa 2 ảnh vào RPS ở nhiều khung (bộ mã hóa AMD chỉ 1), nên đây KHÔNG thay thế được mẫu thật từ AMD
# khi kiểm chứng bit-chính-xác trên GPU; chỉ dùng để thử đường chuyển đổi, đọc tệp và đo tải.
set -euo pipefail
out="${1:-mau-hevc}"; secs="${2:-1}"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"
for spec in 720p:1280x720 1080p:1920x1080 1440p:2560x1440 2160p:3840x2160; do
  name="${spec%%:*}"; size="${spec##*:}"
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=$size:rate=60" -t "$secs" \
    -c:v libx265 -preset ultrafast -pix_fmt yuv420p -an \
    -x265-params "bframes=0:ref=1:keyint=30:min-keyint=30:scenecut=0:open-gop=0:log-level=error" \
    -f hevc "$out/raw_$name.hevc"
  python3 "$here/patch_dpb.py" "$out/raw_$name.hevc" "$out/p_$name.hevc"
  ffmpeg -hide_banner -loglevel error -y -r 60 -f hevc -i "$out/p_$name.hevc" -c copy -tag:v hvc1 "$out/hevc_$name.mp4"
  rm -f "$out/raw_$name.hevc" "$out/p_$name.hevc"
  echo "đã tạo $out/hevc_$name.mp4"
done
