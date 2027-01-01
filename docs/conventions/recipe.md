# `binc.recipe`

How to cook something, in a collection that grows over years. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | [schema.org](https://schema.org/Recipe) |
|---|---|---|
| Name of the node | What it is called | `name` |
| `text` | A few words about it | `description` |
| `yield` | String: how much it makes, such as `4 servings` or `2 loaves`, an [amount](#amounts) | `recipeYield` |
| `prep-time`, `cook-time`, `total-time` | Lengths | `prepTime`, `cookTime`, `totalTime` |
| `photo` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md), as small as it is shown | `image` |
| `added` | A moment | |
| Tags | Labels that people choose, such as `soup`, `quick`, `vegan` | `recipeCategory`, `recipeCuisine`, `keywords` |
| Nodes of type `binc.ingredient` in it | What it needs, in order | `recipeIngredient` |
| Nodes of type `binc.step` in it | What to do, in order | `recipeInstructions` |
| Nodes of type `binc.recipe.part` in it | Parts, such as "For the dough" | `HowToSection` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links, such as the page that it is from | `url` |

- **All fields are optional.** A name and a photo of a handwritten card is a recipe.
- **Lengths** can also be in days. Those that aren't more than zero are unknown.
- **`total-time` isn't the sum of the others,** since dough also has to rest.
- **Folders** keep a collection in order, and nothing else is needed for a cookbook.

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

- **Each belongs to the nearest part or recipe above it.** An ingredient in no recipe belongs to nothing.
- **A recipe in another one** is one of its own, such as a sauce that somebody has put there.

The order between ingredients and steps means nothing. A program can show all ingredients first.

## Amounts

`amount` and `yield` are **what somebody has written,** and are always shown like that.

To cook for more people, a program reads the number at the beginning: `300`, `1.5`, `1/2`, `1 1/2` or `2-3`, with a point and not a comma. The rest is the unit, in any language. If there is no number, as in `a little`, the amount stays as it is.

**So this doesn't need [units](../spec-proposals/sp21-units.md) or exact numbers.** A number with a unit can be a second field later, [next to the text](about.md#a-reference-next-to-a-text), which programs from before don't miss. Units aren't converted by the convention: a cup isn't the same everywhere.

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

## Examples

[`recipes.binc`](examples/recipes.binc) and [what is in it](examples/recipes.json), where `parts` has the nodes of type `binc.recipe.part`. Some things are easy to get wrong:

- "sesame" belongs to "Flat bread", although it is in a folder there. "butter" belongs to "Herb butter".
- "Plum cake" is only a photo.
- "Soup stock" takes two days. Its ingredient is one text, as from an import.
- "Unknown values" has a number in `yield`, a text instead of a length, a length that is less than zero, and one that is zero.
- "sugar" is in no recipe.

```
Baking  binc.folder  #1
  Flat bread  binc.recipe  [quick]  text=For a large pan  yield=6 pieces  prep-time=PT15M  cook-time=PT10M  total-time=PT1H25M  added=2026-12-27T10:00:00Z  #2
    flour  binc.ingredient  amount=300 g  #3
    water  binc.ingredient  amount=180 ml  text=lukewarm  #4
    salt  binc.ingredient  amount=1 pinch  #5
    binc.step  text=Mix everything, and knead for five minutes.  #6
    Rest  binc.step  text=Cover it, and wait for an hour.  photo=PNG, 69 bytes  #7
    For the top  binc.recipe.part  #8
      garlic  binc.ingredient  amount=2-3 cloves  text=finely chopped  #9
      binc.step  text=Fry it with the bread.  #10
    Where it is from  binc.bookmark  url=https://example.com/bread  #11
    If you like  binc.folder  #12
      sesame  binc.ingredient  amount=a little  #13
    Herb butter  binc.recipe  #14
      butter  binc.ingredient  amount=1/2 cup  #15
    Buy flour  binc.task  #16
Plum cake  binc.recipe  photo=PNG, 69 bytes  #17
Soup stock  binc.recipe  total-time=P2D  #18
  1 bunch of carrots, peeled  binc.ingredient  #19
Unknown values  binc.recipe  yield=4  prep-time=ten minutes  cook-time=-PT10M  total-time=PT0S  #20
sugar  binc.ingredient  amount=1 kg  #21
Not a recipe for others  recipe  #22
```

## Decisions

By the spec owner on 2027-01-01, all as proposed:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Is an amount the text that somebody wrote? | Yes. "A pinch" and "2-3" are normal, and nothing has to wait. | A number with a unit, which needs v1.2 and can't say everything |
| 2 | Are steps plain text? | Yes | Texts with formats, which also need v1.2 |

## Changes

- 2026-12-27: The first draft
- 2027-01-01: Accepted, with example files, and what belongs to a recipe in another one
