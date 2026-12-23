//! Caché de tiles ya dibujados, con un presupuesto de memoria y desalojo del
//! menos usado recientemente (LRU).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use pdfu_render::Pixmap;

use super::TileKey;

/// Presupuesto por defecto: 256 MiB de píxeles (unos 256 tiles de 512²).
pub const DEFAULT_BUDGET: usize = 256 << 20;

/// Tiles dibujados, del más al menos usado.
#[derive(Debug)]
pub struct TileCache {
    budget: usize,
    bytes: usize,
    clock: u64,
    entries: HashMap<TileKey, Entry>,
    /// Último uso → tile; el primero es el que se desaloja.
    order: BTreeMap<u64, TileKey>,
}

#[derive(Debug)]
struct Entry {
    pixmap: Arc<Pixmap>,
    used: u64,
}

impl TileCache {
    /// Caché vacía que guarda a lo sumo `budget` bytes de píxeles.
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            bytes: 0,
            clock: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    /// Guarda un tile (o lo sustituye) como el más reciente, y desaloja los
    /// más antiguos hasta volver al presupuesto. Un tile mayor que todo el
    /// presupuesto se guarda igualmente, solo.
    pub fn insert(&mut self, key: TileKey, pixmap: Arc<Pixmap>) {
        self.remove(&key);
        self.clock += 1;
        self.bytes += pixmap.data().len();
        self.order.insert(self.clock, key);
        self.entries.insert(
            key,
            Entry {
                pixmap,
                used: self.clock,
            },
        );
        while self.bytes > self.budget && self.entries.len() > 1 {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes -= entry.pixmap.data().len();
            }
        }
    }

    /// El tile, si está, sin cambiar su antigüedad.
    pub fn get(&self, key: &TileKey) -> Option<&Arc<Pixmap>> {
        self.entries.get(key).map(|entry| &entry.pixmap)
    }

    /// Si el tile está.
    pub fn contains(&self, key: &TileKey) -> bool {
        self.entries.contains_key(key)
    }

    /// Marca el tile como recién usado (si está).
    pub fn touch(&mut self, key: &TileKey) {
        if let Some(entry) = self.entries.get_mut(key) {
            self.order.remove(&entry.used);
            self.clock += 1;
            entry.used = self.clock;
            self.order.insert(self.clock, *key);
        }
    }

    /// Quita un tile.
    pub fn remove(&mut self, key: &TileKey) {
        if let Some(entry) = self.entries.remove(key) {
            self.order.remove(&entry.used);
            self.bytes -= entry.pixmap.data().len();
        }
    }

    /// Quita todos los tiles que no cumplen `keep`.
    pub fn retain(&mut self, mut keep: impl FnMut(&TileKey) -> bool) {
        let doomed: Vec<TileKey> = self
            .entries
            .keys()
            .filter(|key| !keep(key))
            .copied()
            .collect();
        for key in &doomed {
            self.remove(key);
        }
    }

    /// Tiles guardados, en ningún orden concreto.
    pub fn iter(&self) -> impl Iterator<Item = (&TileKey, &Arc<Pixmap>)> {
        self.entries.iter().map(|(key, entry)| (key, &entry.pixmap))
    }

    /// Número de tiles.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Si no hay tiles.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Bytes de píxeles guardados.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use pdfu_render::PixelRect;

    use super::*;

    fn key(page: u32) -> TileKey {
        TileKey {
            document: 1,
            page,
            scale: 1.0_f32.to_bits(),
            rect: PixelRect::sized(2, 2),
        }
    }

    fn tile() -> Arc<Pixmap> {
        // 2 × 2 RGBA = 16 bytes.
        Arc::new(Pixmap::filled(2, 2, [0, 0, 0, 255]).unwrap())
    }

    #[test]
    fn evicts_the_least_recently_used() {
        let mut cache = TileCache::new(48);
        cache.insert(key(1), tile());
        cache.insert(key(2), tile());
        cache.insert(key(3), tile());
        assert_eq!((cache.len(), cache.bytes()), (3, 48));

        cache.touch(&key(1));
        cache.insert(key(4), tile());

        assert!(cache.contains(&key(1)), "touched recently");
        assert!(!cache.contains(&key(2)), "oldest");
        assert!(cache.contains(&key(3)) && cache.contains(&key(4)));
        assert_eq!(cache.bytes(), 48);
    }

    #[test]
    fn replacing_a_tile_does_not_count_it_twice() {
        let mut cache = TileCache::new(1000);
        cache.insert(key(1), tile());
        cache.insert(key(1), tile());
        assert_eq!((cache.len(), cache.bytes()), (1, 16));
        assert_eq!(cache.order.len(), 1);
    }

    #[test]
    fn oversized_tiles_are_kept_alone() {
        let mut cache = TileCache::new(8);
        cache.insert(key(1), tile());
        assert!(cache.contains(&key(1)));
        cache.insert(key(2), tile());
        assert_eq!(cache.len(), 1);
        assert!(cache.contains(&key(2)));
    }

    #[test]
    fn retain_and_remove_keep_the_accounting() {
        let mut cache = TileCache::new(1000);
        for page in 0..5 {
            cache.insert(key(page), tile());
        }
        cache.retain(|key| key.page % 2 == 0);
        assert_eq!((cache.len(), cache.bytes()), (3, 48));
        cache.remove(&key(0));
        cache.remove(&key(1));
        assert_eq!((cache.len(), cache.bytes()), (2, 32));
        assert_eq!(cache.order.len(), 2);
        assert!(cache.get(&key(2)).is_some());
        assert!(!cache.is_empty());
    }
}
