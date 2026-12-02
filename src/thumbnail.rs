//! Native macOS ImageIO cover thumbnail generator (zero extra crate dependencies).

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;

    type CFAllocatorRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFMutableDataRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFNumberRef = *const c_void;
    type CFBooleanRef = *const c_void;
    type CGImageSourceRef = *const c_void;
    type CGImageDestinationRef = *mut c_void;
    type CGImageRef = *const c_void;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;
    const K_CF_NUMBER_FLOAT64_TYPE: isize = 6;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: CFBooleanRef;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;

        fn CFRelease(cf: CFTypeRef);
        fn CFDataCreate(allocator: CFAllocatorRef, bytes: *const u8, length: isize) -> CFDataRef;
        fn CFDataCreateMutable(allocator: CFAllocatorRef, capacity: isize) -> CFMutableDataRef;
        fn CFDataGetLength(the_data: CFDataRef) -> isize;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFNumberCreate(
            allocator: CFAllocatorRef,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> CFNumberRef;
        fn CFDictionaryCreate(
            allocator: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
        fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
        fn CFNumberGetValue(number: CFNumberRef, the_type: isize, value_ptr: *mut c_void) -> u8;
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: CFStringRef;
        static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
        static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
        static kCGImageSourceShouldCacheImmediately: CFStringRef;
        static kCGImagePropertyPixelWidth: CFStringRef;
        static kCGImagePropertyPixelHeight: CFStringRef;
        static kCGImageDestinationLossyCompressionQuality: CFStringRef;

        fn CGImageSourceCreateWithData(
            data: CFDataRef,
            options: CFDictionaryRef,
        ) -> CGImageSourceRef;
        fn CGImageSourceCopyPropertiesAtIndex(
            isrc: CGImageSourceRef,
            index: usize,
            options: CFDictionaryRef,
        ) -> CFDictionaryRef;
        fn CGImageSourceCreateThumbnailAtIndex(
            isrc: CGImageSourceRef,
            index: usize,
            options: CFDictionaryRef,
        ) -> CGImageRef;
        fn CGImageDestinationCreateWithData(
            data: CFMutableDataRef,
            uti: CFStringRef,
            count: usize,
            options: CFDictionaryRef,
        ) -> CGImageDestinationRef;
        fn CGImageDestinationAddImage(
            idst: CGImageDestinationRef,
            image: CGImageRef,
            properties: CFDictionaryRef,
        );
        fn CGImageDestinationFinalize(idst: CGImageDestinationRef) -> bool;
    }

    struct CfOwned(CFTypeRef);

    impl CfOwned {
        fn new(ptr: CFTypeRef) -> Option<Self> {
            if ptr.is_null() { None } else { Some(Self(ptr)) }
        }
        fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for CfOwned {
        fn drop(&mut self) {
            unsafe {
                CFRelease(self.0);
            }
        }
    }

    /// Downscales a raster image so its longest edge is at most `max_px` pixels.
    /// Returns `None` if the image is already within `max_px` or cannot be decoded.
    pub fn downscale_cover(bytes: &[u8], max_px: u32) -> Option<Vec<u8>> {
        if bytes.is_empty() || max_px == 0 {
            return None;
        }
        let is_png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");

        unsafe {
            let cf_data = CfOwned::new(CFDataCreate(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
            ))?;
            let source = CfOwned::new(CGImageSourceCreateWithData(
                cf_data.as_ptr(),
                std::ptr::null(),
            ))?;

            // Skip re-encoding if the source image is already small enough.
            if let Some(props) = CfOwned::new(CGImageSourceCopyPropertiesAtIndex(
                source.as_ptr(),
                0,
                std::ptr::null(),
            )) {
                let mut w: i32 = 0;
                let mut h: i32 = 0;
                let w_val = CFDictionaryGetValue(props.as_ptr(), kCGImagePropertyPixelWidth);
                let h_val = CFDictionaryGetValue(props.as_ptr(), kCGImagePropertyPixelHeight);
                let has_w = !w_val.is_null()
                    && CFNumberGetValue(
                        w_val,
                        K_CF_NUMBER_SINT32_TYPE,
                        (&mut w as *mut i32).cast(),
                    ) != 0;
                let has_h = !h_val.is_null()
                    && CFNumberGetValue(
                        h_val,
                        K_CF_NUMBER_SINT32_TYPE,
                        (&mut h as *mut i32).cast(),
                    ) != 0;
                if has_w && has_h && w > 0 && h > 0 && (w as u32) <= max_px && (h as u32) <= max_px
                {
                    return None;
                }
            }

            let max_size_i32 = max_px as i32;
            let cf_max_size = CfOwned::new(CFNumberCreate(
                std::ptr::null(),
                K_CF_NUMBER_SINT32_TYPE,
                (&max_size_i32 as *const i32).cast(),
            ))?;
            let thumb_keys = [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceThumbnailMaxPixelSize,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceShouldCacheImmediately,
            ];
            let thumb_vals = [
                kCFBooleanTrue,
                cf_max_size.as_ptr(),
                kCFBooleanTrue,
                kCFBooleanTrue,
            ];
            let thumb_opts = CfOwned::new(CFDictionaryCreate(
                std::ptr::null(),
                thumb_keys.as_ptr(),
                thumb_vals.as_ptr(),
                thumb_keys.len() as isize,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            ))?;

            let thumb = CfOwned::new(CGImageSourceCreateThumbnailAtIndex(
                source.as_ptr(),
                0,
                thumb_opts.as_ptr(),
            ))?;

            let out_data = CfOwned::new(CFDataCreateMutable(std::ptr::null(), 0).cast_const())?;
            let uti_bytes: &[u8] = if is_png {
                b"public.png"
            } else {
                b"public.jpeg"
            };
            let uti = CfOwned::new(CFStringCreateWithBytes(
                std::ptr::null(),
                uti_bytes.as_ptr(),
                uti_bytes.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            ))?;

            let dest = CfOwned::new(
                CGImageDestinationCreateWithData(
                    out_data.as_ptr().cast_mut(),
                    uti.as_ptr(),
                    1,
                    std::ptr::null(),
                )
                .cast_const(),
            )?;

            let encode_opts = if is_png {
                None
            } else {
                let quality: f64 = 0.84;
                let cf_quality = CfOwned::new(CFNumberCreate(
                    std::ptr::null(),
                    K_CF_NUMBER_FLOAT64_TYPE,
                    (&quality as *const f64).cast(),
                ))?;
                let keys = [kCGImageDestinationLossyCompressionQuality];
                let vals = [cf_quality.as_ptr()];
                CfOwned::new(CFDictionaryCreate(
                    std::ptr::null(),
                    keys.as_ptr(),
                    vals.as_ptr(),
                    1,
                    &kCFTypeDictionaryKeyCallBacks,
                    &kCFTypeDictionaryValueCallBacks,
                ))
            };

            CGImageDestinationAddImage(
                dest.as_ptr().cast_mut(),
                thumb.as_ptr(),
                encode_opts
                    .as_ref()
                    .map_or(std::ptr::null(), CfOwned::as_ptr),
            );
            if !CGImageDestinationFinalize(dest.as_ptr().cast_mut()) {
                return None;
            }

            let len = CFDataGetLength(out_data.as_ptr());
            let ptr = CFDataGetBytePtr(out_data.as_ptr());
            if len <= 0 || ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            // Keep whichever representation is smaller.
            if slice.len() >= bytes.len() {
                return None;
            }
            Some(slice.to_vec())
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn downscale_cover(_bytes: &[u8], _max_px: u32) -> Option<Vec<u8>> {
        None
    }
}

pub const COVER_MAX_PX: u32 = 256;

pub fn downscale_cover(bytes: &[u8], max_px: u32) -> Option<Vec<u8>> {
    imp::downscale_cover(bytes, max_px)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::downscale_cover;

    fn make_bmp(width: u32, height: u32) -> Vec<u8> {
        let row_stride = (width * 3).div_ceil(4) * 4;
        let pixel_size = row_stride * height;
        let file_size = 54 + pixel_size;
        let mut out = Vec::with_capacity(file_size as usize);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(width as i32).to_le_bytes());
        out.extend_from_slice(&(height as i32).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&pixel_size.to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for y in 0..height {
            for x in 0..width {
                out.push(((x * 255) / width.max(1)) as u8);
                out.push(((y * 255) / height.max(1)) as u8);
                out.push(128);
            }
            let pad = row_stride - width * 3;
            out.extend(std::iter::repeat_n(0u8, pad as usize));
        }
        out
    }

    #[test]
    fn downscales_large_cover_and_skips_small_cover() {
        let big = make_bmp(600, 900);
        let thumb = downscale_cover(&big, 256).expect("expected thumbnail bytes");
        assert!(thumb.len() < big.len() / 20);
        assert!(thumb.starts_with(&[0xFF, 0xD8, 0xFF]));

        let small = make_bmp(120, 180);
        assert!(downscale_cover(&small, 256).is_none());
    }
}
