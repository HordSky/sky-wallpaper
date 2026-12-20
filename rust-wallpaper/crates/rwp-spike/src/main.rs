//! Bản thử bước 2, phần 1: mã hóa video sang H.264 (mục 6.1).

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    win::main()
}

#[cfg(windows)]
mod win {
    use windows::core::{Result, GUID, HSTRING};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    const VIDEO: u32 = 0xFFFF_FFFC;
    const ALL: u32 = 0xFFFF_FFFE;
    const MEAN: u32 = 20_000_000;
    const PEAK: u32 = 24_000_000;

    fn pair(a: u32, b: u32) -> u64 {
        ((a as u64) << 32) | b as u64
    }

    unsafe fn video_type(sub: &GUID, rate: u64) -> Result<IMFMediaType> {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(1920, 1080))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }

    unsafe fn encode(input: &str, output: &str) -> Result<(u64, i64)> {
        let mut attr = None;
        MFCreateAttributes(&mut attr, 1)?;
        let attr = attr.unwrap();
        attr.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(input), &attr)?;
        let rate = reader.GetNativeMediaType(VIDEO, 0)?.GetUINT64(&MF_MT_FRAME_RATE)?;
        reader.SetStreamSelection(ALL, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        reader.SetCurrentMediaType(VIDEO, None, &video_type(&MFVideoFormat_NV12, rate)?)?;

        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(output), None, None)?;
        let h264 = video_type(&MFVideoFormat_H264, rate)?;
        h264.SetUINT32(&MF_MT_AVG_BITRATE, MEAN)?;
        h264.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let stream = writer.AddStream(&h264)?;

        let gop = ((rate >> 32) as f64 / (rate as u32).max(1) as f64).round() as u32;
        let mut cfg = None;
        MFCreateAttributes(&mut cfg, 6)?;
        let cfg = cfg.unwrap();
        for (key, v) in [
            (CODECAPI_AVEncCommonRateControlMode, 1), // VBR giới hạn đỉnh
            (CODECAPI_AVEncCommonMeanBitRate, MEAN),
            (CODECAPI_AVEncCommonMaxBitRate, PEAK),
            (CODECAPI_AVEncMPVGOPSize, gop),
            (CODECAPI_AVEncMPVDefaultBPictureCount, 0),
            (CODECAPI_AVEncVideoMaxNumRefFrame, 1),
        ] {
            cfg.SetUINT32(&key, v)?;
        }
        writer.SetInputMediaType(stream, &reader.GetCurrentMediaType(VIDEO)?, &cfg)?;
        writer.BeginWriting()?;

        let (mut frames, mut first, mut end) = (0u64, None, 0i64);
        loop {
            let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            if let Some(s) = sample {
                let base = *first.get_or_insert(ts);
                s.SetSampleTime(ts - base)?;
                end = ts - base + s.GetSampleDuration().unwrap_or(0);
                writer.WriteSample(stream, &s)?;
                frames += 1;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        writer.Finalize()?;
        Ok((frames, end))
    }

    pub fn main() {
        let a: Vec<String> = std::env::args().collect();
        if a.len() != 3 {
            println!("Cách dùng: rwp-spike <video vào> <ra.mp4>");
            return;
        }
        println!("Đang mã hóa, chờ một chút...");
        let result = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).and_then(|_| encode(&a[1], &a[2]))
        };
        let report = match result {
            Ok((frames, end)) => {
                let secs = (end as f64 / 1e7).max(0.001);
                let mb = std::fs::metadata(&a[2]).map(|m| m.len()).unwrap_or(0) as f64 / 1e6;
                format!(
                    "{frames} khung, {secs:.1} giây ({:.1} fps)\nH.264: {mb:.1} MB ({:.2} MB/s)\nBC1 cùng số khung: {:.0} MB",
                    frames as f64 / secs,
                    mb / secs,
                    (frames * 1_040_384) as f64 / 1e6
                )
            }
            Err(e) => format!("LỖI: {e}"),
        };
        println!("{report}");
        let _ = std::fs::write(std::path::Path::new(&a[2]).with_extension("txt"), report);
    }
}
