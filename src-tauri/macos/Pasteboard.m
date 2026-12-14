#import <AppKit/AppKit.h>

// Materialize each representation while its original owner still supplies the data.
// Keep item boundaries, including file URLs and application-specific types.
static NSArray<NSPasteboardItem *> *snapshot(NSPasteboard *board) {
    NSMutableArray *items = [NSMutableArray array];
    for (NSPasteboardItem *item in board.pasteboardItems) {
        NSPasteboardItem *copy = [NSPasteboardItem new];
        for (NSPasteboardType type in item.types) {
            NSData *data = [item dataForType:type];
            if (!data || ![copy setData:data forType:type]) return nil;
        }
        [items addObject:copy];
    }
    return items;
}

static NSArray<NSPasteboardItem *> *original;
static NSInteger generation = -1;

static void restore(NSPasteboard *board, NSInteger expected) {
    if (board.changeCount == expected) {
        [board clearContents];
        if (original.count) [board writeObjects:original];
    }
    original = nil;
    generation = -1;
}

NSInteger dh_publish_paste(const void *bytes, size_t length) {
    @autoreleasepool {
        NSString *text = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
        if (!text) return -1;
        @synchronized (NSPasteboard.class) {
            NSPasteboard *board = NSPasteboard.generalPasteboard;
            NSInteger before = board.changeCount;
            NSArray *saved = before == generation ? original : snapshot(board);
            if (!saved || board.changeCount != before) return -1;
            original = saved;
            NSInteger owned = [board clearContents];
            if (![board setString:text forType:NSPasteboardTypeString]) {
                restore(board, owned);
                return -1;
            }
            generation = owned;
            return owned;
        }
    }
}

void dh_restore_paste_later(NSInteger expected) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 900 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        @synchronized (NSPasteboard.class) {
            if (generation == expected) restore(NSPasteboard.generalPasteboard, expected);
        }
    });
}
