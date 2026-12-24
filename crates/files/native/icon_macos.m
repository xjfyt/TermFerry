#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

// Only look up a type. No user path is needed for local or remote entries.
size_t tf_extension_icon(const char *ext, unsigned char *out, size_t capacity) {
    @autoreleasepool {
        if (@available(macOS 11.0, *)) {
            UTType *type = [UTType typeWithFilenameExtension:[NSString stringWithUTF8String:ext]];
            if (!type) return 0;
            NSImage *icon = [NSWorkspace.sharedWorkspace iconForContentType:type];
            if (!icon) return 0;
            NSBitmapImageRep *rep = [[NSBitmapImageRep alloc]
                initWithBitmapDataPlanes:NULL pixelsWide:40 pixelsHigh:40
                bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO
                colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
            NSGraphicsContext *context = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
            if (!context) return 0;
            [NSGraphicsContext saveGraphicsState];
            NSGraphicsContext.currentContext = context;
            [icon drawInRect:NSMakeRect(0, 0, 40, 40) fromRect:NSZeroRect
                   operation:NSCompositingOperationCopy fraction:1.0];
            [NSGraphicsContext restoreGraphicsState];
            NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            if (png.length > capacity) return 0;
            [png getBytes:out length:png.length];
            return png.length;
        }
        return 0;
    }
}

#include <sys/acl.h>
#include <sys/xattr.h>

// Like ls, prefer the xattr marker and never follow a directory entry's link.
int tf_mode_marker(const char *path) {
    if (listxattr(path, NULL, 0, XATTR_NOFOLLOW) > 0) return '@';
    acl_t acl = acl_get_link_np(path, ACL_TYPE_EXTENDED);
    if (!acl) return 0;
    acl_entry_t entry;
    int marker = acl_get_entry(acl, ACL_FIRST_ENTRY, &entry) == 0 ? '+' : 0;
    acl_free(acl);
    return marker;
}
