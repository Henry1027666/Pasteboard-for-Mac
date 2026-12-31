use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType, CFURL,
    CFURLPathStyle,
};
use objc2_core_graphics::CGImage;
use objc2_image_io::{
    CGImageDestination, CGImageSource, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceShouldCache, kCGImageSourceThumbnailMaxPixelSize,
};
use std::path::Path;

pub struct ImagePreview {
    pub png: Vec<u8>,
    pub width: u64,
    pub height: u64,
}

pub fn make_thumbnail(bytes: &[u8]) -> Option<ImagePreview> {
    let data = CFData::from_bytes(bytes);
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    make_preview(&source, 256)
}

pub fn make_detail_preview(path: &Path, maximum_pixel_size: i32) -> Option<ImagePreview> {
    let path = CFString::from_str(&path.to_string_lossy());
    let url = CFURL::with_file_system_path(
        None,
        Some(&path),
        CFURLPathStyle::CFURLPOSIXPathStyle,
        false,
    )?;
    let source = unsafe { CGImageSource::with_url(&url, None) }?;
    make_preview(&source, maximum_pixel_size)
}

fn make_preview(source: &CGImageSource, maximum_pixel_size: i32) -> Option<ImagePreview> {
    let properties = unsafe { source.properties_at_index(0, None) }.map(|properties| unsafe {
        CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(properties)
    });
    let width = image_dimension(properties.as_deref(), unsafe { kCGImagePropertyPixelWidth });
    let height = image_dimension(properties.as_deref(), unsafe {
        kCGImagePropertyPixelHeight
    });
    let maximum = CFNumber::new_i32(preview_pixel_size(maximum_pixel_size, width, height));
    let keys = unsafe {
        [
            kCGImageSourceThumbnailMaxPixelSize,
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCache,
        ]
    };
    let values: [&CFType; 4] = [
        maximum.as_ref(),
        CFBoolean::new(true).as_ref(),
        CFBoolean::new(true).as_ref(),
        CFBoolean::new(false).as_ref(),
    ];
    let options = CFDictionary::from_slices(&keys, &values);
    let options = unsafe { CFRetained::cast_unchecked::<CFDictionary>(options) };
    let image = unsafe { source.thumbnail_at_index(0, Some(&options)) }?;

    let output = CFMutableData::new(None, 0)?;
    let png_type = CFString::from_str("public.png");
    let destination = unsafe { CGImageDestination::with_data(&output, &png_type, 1, None) }?;
    unsafe {
        destination.add_image(&image, None);
        if !destination.finalize() {
            return None;
        }
    }
    let output_data: &CFData = output.as_ref();
    Some(ImagePreview {
        png: output_data.to_vec(),
        width: width.unwrap_or_else(|| CGImage::width(Some(&image)) as u64),
        height: height.unwrap_or_else(|| CGImage::height(Some(&image)) as u64),
    })
}

fn preview_pixel_size(requested: i32, width: Option<u64>, height: Option<u64>) -> i32 {
    let requested = requested.max(1) as u64;
    let original = width
        .zip(height)
        .map(|(width, height)| width.max(height))
        .unwrap_or(requested);
    requested.min(original).max(1).min(i32::MAX as u64) as i32
}

fn image_dimension(
    properties: Option<&CFDictionary<CFString, CFType>>,
    key: &CFString,
) -> Option<u64> {
    properties?
        .get(key)?
        .downcast_ref::<CFNumber>()?
        .as_i64()
        .and_then(|value| u64::try_from(value).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_preview_is_bounded_and_never_upscales() {
        assert_eq!(preview_pixel_size(1200, Some(480), Some(843)), 843);
        assert_eq!(preview_pixel_size(1200, Some(2400), Some(1800)), 1200);
        assert_eq!(preview_pixel_size(1200, None, None), 1200);
    }
}
