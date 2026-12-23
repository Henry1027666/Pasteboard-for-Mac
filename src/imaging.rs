use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::CGImage;
use objc2_image_io::{
    CGImageDestination, CGImageSource, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceThumbnailMaxPixelSize,
};

pub struct ImagePreview {
    pub png: Vec<u8>,
    pub width: u64,
    pub height: u64,
}

pub fn make_thumbnail(bytes: &[u8]) -> Option<ImagePreview> {
    let data = CFData::from_bytes(bytes);
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    let properties = unsafe { source.properties_at_index(0, None) }.map(|properties| unsafe {
        CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(properties)
    });
    let width = image_dimension(properties.as_deref(), unsafe { kCGImagePropertyPixelWidth });
    let height = image_dimension(properties.as_deref(), unsafe {
        kCGImagePropertyPixelHeight
    });

    let maximum = CFNumber::new_i32(256);
    let keys = unsafe {
        [
            kCGImageSourceThumbnailMaxPixelSize,
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
        ]
    };
    let values: [&CFType; 3] = [
        maximum.as_ref(),
        CFBoolean::new(true).as_ref(),
        CFBoolean::new(true).as_ref(),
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
