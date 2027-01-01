import "./styles.css";

import { closeEditor, connect, editorAction, frontendReady, type Action, type Update } from "./api";
import { mountEditorMenu } from "./components/editor-menu";
import menuMarkup from "./components/editor-menu.html?raw";
import { mountEditor } from "./components/editor";
import editorMarkup from "./components/editor.html?raw";
import { mountModelSetup } from "./components/model-setup";
import setupMarkup from "./components/model-setup.html?raw";
import { mountWindow } from "./components/window";
import { element, mountLabels } from "./dom";
import { bindShortcuts } from "./shortcuts";
import { applyTheme } from "./theme/theme";

async function start() {
  element("workspace").innerHTML = editorMarkup + setupMarkup + menuMarkup;

  let render = (_update: Update) => {};
  const { initial, labels, language, shortcuts, theme } = await connect((update) => render(update));
  document.documentElement.lang = language;
  applyTheme(theme);
  mountLabels(labels);

  let activation = initial.activation;
  let revision = initial.revision;
  let queued = Promise.resolve();
  function dispatch(action: Action) {
    const activeSession = activation;
    const activeRevision = revision;
    queued = queued.then(() => editorAction(activeSession, activeRevision, action)).catch(() => {
      editor.showError(labels["correction-failed"]);
    });
  }

  const editor = mountEditor(dispatch, labels);
  const renderSetup = mountModelSetup(() => dispatch({ type: "retry" }), language);
  const close = () => {
    void closeEditor().catch(console.warn);
  };
  mountWindow(close);
  bindShortcuts(shortcuts, editor, close);
  const closeMenu = mountEditorMenu(editor.input, editor.readText, () => revision, editor.showError);
  render = (update) => {
    if (update.revision !== revision || update.model) closeMenu();
    activation = update.activation;
    revision = update.revision;
    document.documentElement.toggleAttribute("data-animate", update.animations);
    editor.render(update.editor, update.text, update.correctionDiff, !update.model, update.focus);
    renderSetup(update.model, update.focus);
  };

  render(initial);
  await frontendReady();
}

void start().catch(console.error);
