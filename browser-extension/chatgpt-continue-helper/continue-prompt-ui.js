"use strict";

// Both the popup and dashboard edit the same tab-state record.
function mountContinuePromptEditor(container, tab, routeKey, state) {
  const binding = tab && Number.isInteger(tab.id) && routeKey ? tab.id + ':' + routeKey : '';
  if (container.continuePromptEditor?.binding === binding && binding) {
    container.continuePromptEditor.sync(state);
    return;
  }
  container.replaceChildren();
  container.continuePromptEditor = null;
  if (!binding || !state) {
    container.hidden = !binding;
    if (binding) container.textContent = 'Continue prompt settings unavailable.';
    return;
  }
  container.hidden = false;

  const editor = document.createElement('div');
  editor.className = 'continue-prompt-editor';
  const label = document.createElement('label');
  const toggle = document.createElement('input');
  toggle.type = 'checkbox';
  const caption = document.createElement('strong');
  caption.textContent = 'Use Custom Continue Prompt';
  label.append(toggle, caption);
  const fields = document.createElement('div');
  const input = document.createElement('textarea');
  input.rows = 5;
  input.maxLength = ContinueCore.MAX_PROMPT_CHARS;
  input.placeholder = 'Enter a continuation prompt for this tab';
  input.setAttribute('aria-label', 'Custom continue prompt');
  const buttons = document.createElement('div');
  buttons.className = 'continue-prompt-actions';
  const save = document.createElement('button');
  save.type = 'button';
  save.textContent = 'Save prompt';
  const reset = document.createElement('button');
  reset.type = 'button';
  reset.textContent = 'Reset to default';
  const note = document.createElement('small');
  note.setAttribute('role', 'status');
  note.textContent = 'Blank or disabled uses the default. Changes apply to subsequent continuations.';
  buttons.append(save);
  fields.append(input, buttons);
  editor.append(label, fields, note);
  container.append(editor);

  let saved = { enabled: false, text: '' };
  let pending = false;
  function sync(next) {
    if (pending || !next || input.value !== saved.text) return;
    saved = {
      enabled: next.useCustomContinuePrompt === true,
      text: typeof next.customContinuePrompt === 'string' ? next.customContinuePrompt : '',
    };
    toggle.checked = saved.enabled;
    input.value = saved.text;
    fields.hidden = !saved.enabled;
  }
  async function persist(enabled, text, success, keepDraft = false) {
    if (pending) return;
    const draft = input.value;
    pending = true;
    toggle.disabled = input.disabled = save.disabled = reset.disabled = true;
    note.textContent = 'Saving...';
    try {
      const result = await chrome.runtime.sendMessage({
        type: ContinueCore.PREFIX + 'ui', command: 'selection',
        args: {tabId: tab.id, routeKey, patch: {
          useCustomContinuePrompt: enabled, customContinuePrompt: text,
        }},
      });
      if (!result?.ok || !result.binding) throw new Error('save-unconfirmed');
      saved = {
        enabled: result.binding.useCustomContinuePrompt === true,
        text: typeof result.binding.customContinuePrompt === 'string' ? result.binding.customContinuePrompt : '',
      };
      input.value = keepDraft ? draft : saved.text;
      note.textContent = success;
    } catch {
      note.textContent = 'Could not save. Check that this tab still displays the same chat and try again.';
    } finally {
      pending = false;
      toggle.disabled = input.disabled = save.disabled = reset.disabled = false;
      toggle.checked = saved.enabled;
      fields.hidden = !saved.enabled;
    }
  }
  toggle.addEventListener('change', () => {
    fields.hidden = !toggle.checked;
    void persist(toggle.checked, saved.text,
      toggle.checked ? 'Enabled. Save the text to apply edits.' : 'Disabled. Using the default prompt.', true);
  });
  save.addEventListener('click', () => {
    void persist(true, input.value, input.value.trim() ? 'Custom prompt saved.' : 'Blank prompt saved. Using the default.');
  });
  reset.addEventListener('click', () => {
    void persist(false, '', 'Reset to the default prompt.');
  });
  // Reset is also available while disabled, so a saved but inactive prompt can be cleared.
  editor.append(reset);
  container.continuePromptEditor = { binding, sync };
  sync(state);
}