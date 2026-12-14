import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Check, FolderPlus, FolderX } from 'lucide-react';
import { api, errorMessage, type MeetingFolder } from '@/lib/api';
import { Command, CommandEmpty, CommandInput, CommandItem, CommandList, Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';

/** Moves a note into a folder, out of one, or into a new one typed on the spot. */
export function FolderPicker({
  noteId,
  folderId,
  folders,
  children,
  align = 'start',
  onMoved,
}: {
  noteId: string;
  folderId: string | null;
  folders: MeetingFolder[];
  children: React.ReactNode;
  align?: 'start' | 'end';
  onMoved?: (folderId: string | null) => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  useEffect(() => {
    if (open) setQuery('');
  }, [open]);

  const move = async (target: string | null) => {
    setOpen(false);
    try {
      await api.notetaker.update(noteId, { folder_id: target });
      onMoved?.(target);
    } catch (e) {
      toast.error('Note not moved', { description: errorMessage(e) });
    }
  };
  const create = async () => {
    const name = query.trim();
    if (!name) return;
    setOpen(false);
    try {
      const id = await api.notetaker.createFolder(name);
      await api.notetaker.update(noteId, { folder_id: id });
      onMoved?.(id);
    } catch (e) {
      toast.error('Folder not created', { description: errorMessage(e) });
    }
  };
  const typed = query.trim();
  const exists = folders.some((f) => f.name.toLowerCase() === typed.toLowerCase());

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent align={align} className="w-[260px] p-0" onClick={(e) => e.stopPropagation()}>
        <Command>
          <CommandInput placeholder={folders.length ? 'Find or create a folder' : 'Name a new folder'} value={query} onValueChange={setQuery} maxLength={60} />
          <CommandList>
            {!typed && folders.length === 0 && <div className="px-2.5 py-5 text-center text-sm text-ink-muted">Type a name to create your first folder.</div>}
            {typed && <CommandEmpty>No folder with that name.</CommandEmpty>}
            {folders.map((f) => (
              <CommandItem key={f.id} value={f.name} onSelect={() => void move(f.id)}>
                <span className="min-w-0 flex-1 truncate">{f.name}</span>
                {f.id === folderId ? <Check className="size-4 shrink-0" strokeWidth={2} /> : <span className="shrink-0 text-xs tabular-nums text-ink-faint">{f.notes}</span>}
              </CommandItem>
            ))}
            {typed && !exists && (
              <CommandItem value={`create ${typed}`} onSelect={() => void create()}>
                <FolderPlus className="size-4 shrink-0 text-ink-muted" strokeWidth={1.8} />
                <span className="min-w-0 flex-1 truncate">Create “{typed}”</span>
              </CommandItem>
            )}
            {folderId && !typed && (
              <CommandItem value="remove from folder" onSelect={() => void move(null)}>
                <FolderX className="size-4 shrink-0 text-ink-muted" strokeWidth={1.8} />
                Remove from folder
              </CommandItem>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
