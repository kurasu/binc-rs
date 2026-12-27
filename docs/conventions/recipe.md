# `binc.recipe`

Status: **draft** of 2026-12-27, to be decided. No program has it yet.

How to cook something, in a collection that grows over years. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | [schema.org](https://schema.org/Recipe) |
|---|---|---|
| Name of the node | What it is called | `name` |
| `text` | A few words about it | `description` |
| `yield` | String: how much it makes, such as `4 servings` or `2 loaves`, an [amount](#amounts) | `recipeYield` |
| `prep-time`, `cook-time`, `total-time` | Lengths | `prepTime`, `cookTime`, `totalTime` |
| `photo` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md), as small as it is shown | `image` |
| `added` | A moment, as for a [bookmark](bookmark.md) | |
| Tags | Labels that people choose, such as `soup`, `quick`, `vegan` | `recipeCategory`, `recipeCuisine`, `keywords` |
| Nodes of type `binc.ingredient` in it | What it needs, in order | `recipeIngredient` |
| Nodes of type `binc.step` in it | What to do, in order | `recipeInstructions` |
| Nodes of type `binc.recipe.part` in it | Parts, such as "For the dough" | `HowToSection` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links, such as the page that it is from | `url` |

- **All fields are optional.** A name and a photo of a handwritten card is a recipe.
- **`total-time` isn't the sum of the others,** since dough also has to rest.
- **Folders** keep a collection in order, and nothing else is needed for a cookbook.

```
Baking  binc.folder
  Flat bread  binc.recipe  [quick]  yield=6 pieces  prep-time=PT15M  total-time=PT1H15M  added=2026-12-27T10:00:00Z
    flour  binc.ingredient  amount=300 g
    water  binc.ingredient  amount=180 ml  text=lukewarm
    salt  binc.ingredient  amount=1 pinch
    binc.step  text=Mix everything, and knead for five minutes.
    binc.step  text=Let it rest for an hour.
    For the top  binc.recipe.part
      garlic  binc.ingredient  amount=2-3 cloves
      binc.step  text=Chop it, and fry it with the bread.
    Where it is from  binc.bookmark  url=https://example.com/bread
```

## `binc.ingredient`

| Field | Value |
|---|---|
| Name of the node | What it is, such as `flour` |
| `amount` | String: how much of it, see below |
| `text` | A remark, such as `finely chopped` |

An import often has only one text for all of that, such as `1 cup of sugar`. It becomes the name, without an `amount`. A program may offer to take it apart, but doesn't do so silently, since that goes wrong in many languages.

## `binc.step`

| Field | Value |
|---|---|
| `text` | What to do |
| Name of the node | A title, which most steps don't have |
| `photo` | Image, small |

The text is plain. So steps don't have to wait for texts with formats ([SP19](../spec-proposals/sp19-texts.md)).

## Parts

`binc.recipe.part` has a name, and ingredients and steps in it. It isn't a folder, because a program has to [find it](folder.md#not-for-what-programs-look-for). Ingredients and steps in a folder, or in a node that a program doesn't know, still belong to the recipe, as tasks do.

The order between ingredients and steps means nothing. A program can show all ingredients first.

## Amounts

`amount` and `yield` are **what somebody has written,** and are always shown like that.

To cook for more people, a program reads the number at the beginning: `300`, `1.5`, `1/2`, `1 1/2` or `2-3`, with a point and not a comma. The rest is the unit, in any language. If there is no number, as in `a little`, the amount stays as it is.

**So this doesn't need [exact numbers with a unit](../spec-proposals/sp21-amounts.md) in the format.** If those come, they can be a second field [next to the text](about.md#a-reference-next-to-a-text), which programs from before don't miss. Units aren't converted by the convention: a cup isn't the same everywhere.

## With other things

- **A shopping list** is a list of [tasks](task.md). A program adds one for each ingredient, such as "flour, 300 g".
- **A plan for the week** has [events](event.md), each with a bookmark or, later, a reference to the recipe.
- **A recipe on a web page** often has the form of schema.org inside. A program loads the page only when somebody asks for it. It keeps the address as a bookmark, so that it is known who wrote it.

## Not in it

| | Why |
|---|---|
| Stars, and when it was last cooked | Different for each person. In a document of one's own, tags work. |
| Which ingredient belongs to which step | [Cooklang](https://cooklang.org/docs/spec/) has it, but most recipes don't. A reference in a step can be added. |
| Another recipe as an ingredient, such as a sauce | The same |
| Tools, calories, cost | In few recipes, and can be added |

## What it needs

Nothing in the format.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Is an amount the text that somebody wrote? | **Yes.** "A pinch" and "2-3" are normal, and nothing has to wait. |
| 2 | Are steps plain text? | **Yes** |
| 3 | Does everything that people collect get [`added`](../conventions-ideas.md#what-collections-have-in-common)? | **Yes,** with the reasons that were given for bookmarks |

## Changes

- 2026-12-27: The first draft
