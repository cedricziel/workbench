# Writing prompts

The prompt is the whole input to an attempt. Nothing else carries over from
your conversation.

## What the code does with it

- The prompt is trimmed. An empty prompt is rejected before an attempt exists.
- The first line becomes the commit summary in the repository.
- The built-in agent uses the first line as the page title and prints the
  whole prompt on the page. Put the title first.

## Write it so it stands alone

1. First line: a short title for the change, under about 70 characters.
2. Then say what the app should show or do, in concrete terms: sections, copy,
   behavior.
3. Name constraints that must hold: the `entry` file, no server code, files not
   to touch.
4. Say what done looks like, so you can check the result.

## Rules

- One change per prompt. Two unrelated changes make a failure hard to place.
- Describe the result, not the steps.
- Do not paste secrets, tokens, or private URLs. The prompt is stored on the
  attempt and committed history carries its first line.
- On a retry, change the prompt only for a reason you can name from the error.
  See `diagnosing-failures`.

## Example

```
Coffee shop landing page

A single page for Bean There. Sections: hero with the shop name, a menu list
of five drinks with prices, opening hours, and an address block. Static HTML
and CSS only. Keep index.html as the entry file.
```
