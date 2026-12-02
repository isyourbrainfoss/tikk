# Store order

Sort by store reorders the open top-level items of one list into a walking order. Subtasks stay under their parent and are not sorted on their own. The new order is written to `X-APPLE-SORT-ORDER`, so a later sync shows the same order in Nextcloud Tasks and Tasks.org.

The built-in layouts for Coop Mega and Rema 1000 are editable guesses. They are not floor plans from Coop or Reitan. Restore default stores in the Stores window puts the built-in layouts back. A layout you added yourself is left alone. Deleting a built-in layout stays deleted until that restore.

## Layouts

A layout is an ordered list of aisles. Each aisle has a stable slug (`produce`, `dairy`, `hygiene`, …) and a display name. Renaming an aisle keeps the slug, so the dictionary still matches. A new aisle gets a `custom-` slug. The virtual bucket Annet is not an aisle: anything the categoriser does not place goes there, after every aisle, and keeps its relative order.

Edit layouts from the app menu, Stores. Move an aisle with the up and down buttons or by dragging the row.

Per list, the last store you sorted by is remembered and preselected the next time.

## Categoriser

```rust
pub trait Categorizer {
    fn categorize(&self, items: &[ItemText], layout: &StoreLayout) -> Vec<Option<CategoryId>>;
}
```

`categorize_async` returns the same answer in a future, so a later categoriser can do its work off the UI thread. Nothing in the trait takes a network client or a key.

`KeywordCategorizer` strips a leading quantity (`2 l melk`, `3x yoghurt`, `500 g kjøttdeig`), lowercases, and folds æ/ø/å and common accents. A keyword shorter than 4 characters matches a whole token, so `ris` does not match inside `frisk`. A keyword of 4 or more characters may match a prefix or a suffix (`lettmelk` ends with `melk`). Five or more may match inside the name. The longest match wins. The dictionary has several hundred Norwegian grocery names, including plurals, compounds, and a few brands (Norvegia, Bremykt).

`LearnedCategorizer` is not a separate type. `ChainCategorizer` looks up the folded item name in the learned map first. If that slug exists in the current layout, it wins over the dictionary. Set category in the row menu writes that map. Dragging an item only changes sibling order. It does not learn the aisle of the row it lands next to, so a banana dropped among household items stays a banana.

`UnconfiguredBot` implements `Categorizer` and returns `None` for every item. That is the extension point for a later bot. It does not call the network and it has no API key. A bot would implement the same trait, do its work inside `categorize_async`, and sit in front of `ChainCategorizer`. Until that exists, unknown items stay in Annet.

## Sort

`plan_store_sort` is stable inside an aisle: two bananas keep their previous order. Only tasks whose `X-APPLE-SORT-ORDER` actually changes are rewritten, and those rows are marked dirty. Sorting again, when nothing moves, writes nothing.

The list menu action writes the order immediately and shows an undo toast. Undo restores the previous values and does not ask for a sync. Dismissing the toast does. A sync that was already due can still push the new order before you press Undo; Undo then marks the old order dirty again.

In the list, a dim aisle heading is shown when the list remembers a store. Headings follow the categoriser, including Annet.

## Command line

```sh
tikk --sort-by-store "Handleliste" "Coop Mega"
```

This opens the local database, sorts that list, marks the moved tasks dirty, and exits. It does not open a window and it does not sync by itself. The next time the app runs, the sync worker pushes the dirty tasks.

## Limits

- Only open top-level items are reordered. A completed item stays where it was. A subtask follows its parent.
- Quantity stripping handles a short prefix (a count, `Nx`, or a number plus a unit such as `l`, `dl`, `g`, `kg`, `stk`). A quantity in the middle of the name is left as text.
- The dictionary is Norwegian grocery words. A hardware list will mostly land in Annet until you set categories.
- Learning is global for a folded name, not per list and not per store. `melk` → drinks applies the next time any layout contains the drinks slug.
- There is no network categoriser in this version.
