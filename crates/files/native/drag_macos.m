#import <AppKit/AppKit.h>
#include <stdio.h>

// The provider retains userInfo, but not its delegate. Do not let the drag
// source outlive the promised write or retain an SSH session in a pasteboard.
typedef int (*TFWrite)(void *, const char *);
typedef void (*TFRelease)(void *);

@interface TFFileSource : NSObject <NSFilePromiseProviderDelegate,NSDraggingSource>
@property (copy) NSString *name;
@property (strong) NSOperationQueue *worker;
@property (assign) void *context;
@property (assign) TFWrite writer;
@property (assign) TFRelease releaseContext;
@end

@implementation TFFileSource
- (void *)takeContext {
    @synchronized(self) {
        void *value = _context;
        _context = NULL;
        return value;
    }
}
- (void)discard {
    void *ctx = [self takeContext];
    if (ctx) _releaseContext(ctx);
}
- (void)dealloc {
    if (_context) _releaseContext(_context);
}
- (NSDragOperation)draggingSession:(NSDraggingSession *)s
    sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    return context == NSDraggingContextOutsideApplication ? NSDragOperationCopy : NSDragOperationNone;
}
- (void)draggingSession:(NSDraggingSession *)s endedAtPoint:(NSPoint)p operation:(NSDragOperation)operation {
    if (operation == NSDragOperationNone) {
        [self discard];
    } else {
        // A receiver can request a write after the mouse-up callback. Bound
        // the lifetime of unclaimed promises without timing out active writes.
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 60 * NSEC_PER_SEC),
                       dispatch_get_main_queue(), ^{ [self discard]; });
    }
}
- (NSString *)filePromiseProvider:(NSFilePromiseProvider *)provider fileNameForType:(NSString *)type {
    return self.name;
}
- (NSOperationQueue *)operationQueueForFilePromiseProvider:(NSFilePromiseProvider *)provider {
    return self.worker;
}
- (void)filePromiseProvider:(NSFilePromiseProvider *)provider writePromiseToURL:(NSURL *)url
        completionHandler:(void (^)(NSError *))completion {
    void *ctx = [self takeContext];
    BOOL ok = NO;
    if (ctx) {
        if (url.isFileURL && url.fileSystemRepresentation)
            ok = self.writer(ctx, url.fileSystemRepresentation) == 1;
        self.releaseContext(ctx);
    }
    completion(ok ? nil : [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileWriteUnknownError userInfo:nil]);
}
@end

// Always takes ownership of context, including during drag setup failure.
int tf_drag_macos(const char *name, int directory, void *context, TFWrite writer, TFRelease releaseContext) {
    @autoreleasepool {
        TFFileSource *source = [TFFileSource new];
        source.releaseContext = releaseContext;
        source.context = context;
        source.writer = writer;
        @try {
            NSEvent *event = NSApp.currentEvent;
            NSView *view = event.window.contentView;
            if (!view || event.type != NSEventTypeLeftMouseDragged) return 0;
            source.name = [NSString stringWithUTF8String:name];
            if (!source.name.length) return 0;
            source.worker = [NSOperationQueue new];
            source.worker.qualityOfService = NSQualityOfServiceUserInitiated;
            NSFilePromiseProvider *promise = [[NSFilePromiseProvider alloc]
                initWithFileType:directory ? @"public.folder" : @"public.data" delegate:source];
            promise.userInfo = source;
            NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:promise];
            NSPoint point = [view convertPoint:event.locationInWindow fromView:nil];
            NSImage *image = [NSImage imageNamed:directory ? NSImageNameFolder : NSImageNameMultipleDocuments];
            [item setDraggingFrame:NSMakeRect(point.x-16,point.y-16,32,32) contents:image];
            NSDraggingSession *session = [view beginDraggingSessionWithItems:@[item] event:event source:source];
            session.animatesToStartingPositionsOnCancelOrFail = YES;
            return session != nil;
        } @catch (NSException *exception) {
            [source discard];
            return 0;
        }
    }
}

int tf_publish_macos(const char *from, const char *to) {
    return renamex_np(from, to, RENAME_EXCL);
}
