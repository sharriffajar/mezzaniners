use std::ffi::CStr;
use std::ptr;

use mezzanine::{
    mezzaniners_encode_ffv1_yuv, mezzaniners_encode_prores_yuv422, mezzaniners_encode_utvideo_rgb,
    mezzaniners_encode_utvideo_yuv, mezzaniners_free_buffer, mezzaniners_version, MezzBuffer,
    MEZZ_ERR_INVALID_ARG, MEZZ_ERR_NULL, MEZZ_OK,
};

#[test]
fn version_string_valid() {
    let p = mezzaniners_version();
    assert!(!p.is_null());
    let s = unsafe { CStr::from_ptr(p) }.to_str().unwrap();
    assert_eq!(s, env!("CARGO_PKG_VERSION"));
}

#[test]
fn null_guards_and_free_safe() {
    unsafe {
        mezzaniners_free_buffer(ptr::null_mut());
        let mut buf = MezzBuffer::default();
        assert_eq!(
            mezzaniners_encode_utvideo_rgb(ptr::null(), 0, 16, 16, 0, 1, 1, &mut buf),
            MEZZ_ERR_NULL
        );
        assert_eq!(
            mezzaniners_encode_utvideo_yuv(
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                16,
                16,
                0,
                1,
                1,
                &mut buf
            ),
            MEZZ_ERR_NULL
        );
        assert_eq!(
            mezzaniners_encode_ffv1_yuv(
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                16,
                16,
                0,
                1,
                1,
                1,
                &mut buf
            ),
            MEZZ_ERR_NULL
        );
        assert_eq!(
            mezzaniners_encode_prores_yuv422(
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                16,
                16,
                2,
                0,
                &mut buf
            ),
            MEZZ_ERR_NULL
        );
        mezzaniners_free_buffer(&mut buf);
    }
}

#[test]
fn invalid_args_rejected() {
    let rgb = vec![0u8; 16 * 16 * 3];
    let y = vec![128u8; 16 * 16];
    let u = [128u8; 16 * 8];
    let v = [128u8; 16 * 8];
    let mut buf = MezzBuffer::default();
    unsafe {
        assert_eq!(
            mezzaniners_encode_utvideo_rgb(rgb.as_ptr(), rgb.len(), 16, 16, 0, 99, 1, &mut buf),
            MEZZ_ERR_INVALID_ARG
        );
        assert_eq!(
            mezzaniners_encode_ffv1_yuv(
                y.as_ptr(),
                y.len(),
                u.as_ptr(),
                u.len(),
                v.as_ptr(),
                v.len(),
                16,
                16,
                9,
                1,
                1,
                1,
                &mut buf
            ),
            MEZZ_ERR_INVALID_ARG
        );
        assert_eq!(
            mezzaniners_encode_prores_yuv422(
                y.as_ptr(),
                y.len(),
                u.as_ptr(),
                u.len(),
                v.as_ptr(),
                v.len(),
                16,
                16,
                9,
                0,
                &mut buf
            ),
            MEZZ_ERR_INVALID_ARG
        );
    }
}

#[test]
fn encode_and_free_roundtrip_all_codecs() {
    let w = 32u32;
    let h = 16u32;
    let rgb = vec![64u8; (w * h * 3) as usize];
    let y = vec![120u8; (w * h) as usize];
    let u422 = vec![128u8; (w * h / 2) as usize];
    let v422 = vec![128u8; (w * h / 2) as usize];
    let u420 = vec![128u8; (w * h / 4) as usize];
    let v420 = vec![128u8; (w * h / 4) as usize];
    let mut buf = MezzBuffer::default();

    unsafe {
        assert_eq!(
            mezzaniners_encode_utvideo_rgb(rgb.as_ptr(), rgb.len(), w, h, 0, 1, 1, &mut buf),
            MEZZ_OK
        );
        assert_eq!(&buf.fourcc, b"ULRG");
        assert!(buf.len > 0);
        mezzaniners_free_buffer(&mut buf);

        assert_eq!(
            mezzaniners_encode_utvideo_yuv(
                y.as_ptr(),
                y.len(),
                u420.as_ptr(),
                u420.len(),
                v420.as_ptr(),
                v420.len(),
                w,
                h,
                0,
                3,
                1,
                &mut buf
            ),
            MEZZ_OK
        );
        assert_eq!(&buf.fourcc, b"ULY0");
        assert!(buf.len > 0);
        mezzaniners_free_buffer(&mut buf);

        assert_eq!(
            mezzaniners_encode_ffv1_yuv(
                y.as_ptr(),
                y.len(),
                u420.as_ptr(),
                u420.len(),
                v420.as_ptr(),
                v420.len(),
                w,
                h,
                0,
                1,
                2,
                2,
                &mut buf
            ),
            MEZZ_OK
        );
        assert_eq!(&buf.fourcc, b"FFV1");
        assert!(buf.len > 0);
        mezzaniners_free_buffer(&mut buf);

        assert_eq!(
            mezzaniners_encode_prores_yuv422(
                y.as_ptr(),
                y.len(),
                u422.as_ptr(),
                u422.len(),
                v422.as_ptr(),
                v422.len(),
                w,
                h,
                2,
                0,
                &mut buf
            ),
            MEZZ_OK
        );
        assert_eq!(&buf.fourcc, b"apcn");
        assert!(buf.len > 0);
        mezzaniners_free_buffer(&mut buf);
    }
}
