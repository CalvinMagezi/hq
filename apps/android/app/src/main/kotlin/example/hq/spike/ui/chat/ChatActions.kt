package example.hq.spike.ui.chat

import android.net.Uri
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.Block
import example.hq.spike.ui.chat.blocks.ChartSpec

/** Everything the chat screen can ask for. A plain bag of functions, so the screen can also be drawn from a fixed state. */
class ChatActions(
    val onDraft: (String) -> Unit = {},
    /** The microphone: listens and writes the words into the box at the cursor (the selection's start and end), and stops again. */
    val onDictate: (Int, Int) -> Unit = { _, _ -> },
    val onStopDictating: () -> Unit = {},
    /** Send while the microphone listens: stop, then send. */
    val onDictateSend: () -> Unit = {},
    /** A system screen (photo, file, camera) is about to open from the composer. */
    val onPicking: () -> Unit = {},
    /** The message box was tapped: the speech model is worth having ready. */
    val onWantSpeech: () -> Unit = {},
    /** A misheard word is to be swapped for what was offered, or the offer was wrong. */
    val onAcceptFix: (online.agenthq.lexicon.WordFix, String) -> Unit = { _, _ -> },
    val onRejectFix: (online.agenthq.lexicon.WordFix, String) -> Unit = { _, _ -> },
    val onSend: () -> Unit = {},
    /** What to do with a message written while HQ replies: true for a job of its own. */
    val onBeside: (Boolean) -> Unit = {},
    /** Whether something in the open chat waits for the owner's approval. */
    val onAsksOwner: (Boolean) -> Unit = {},
    val onOpenJob: (example.hq.spike.data.StreamMark) -> Unit = {},
    val onStopJob: (String) -> Unit = {},
    val onRetrySend: (String) -> Unit = {},
    /** Removes a message still waiting on the phone to be sent. */
    val onRemoveQueued: (String) -> Unit = {},
    /** A quick-reply button on a card: the card's id and the text to send as the reply to it. */
    val onQuickReply: (String, String) -> Unit = { _, _ -> },
    /** Something else on a card: the field opens on that card. */
    val onQuickOther: (String) -> Unit = {},
    /** A tap on what HQ says is pending sends its request; the cross and the tick tell HQ and hide it. */
    val onNowPick: (NowSuggestion) -> Unit = {},
    val onNowAnswer: (NowSuggestion, String) -> Unit = { _, _ -> },
    /** The brief's taps: the card opens, Got it, Later today, Skip today, Start on some tasks, a small choice on one task, Undo. */
    val brief: BriefActions = BriefActions(),
    val onStop: () -> Unit = {},
    /** Send now on a message HQ holds for its next step: the running reply ends and HQ answers it at once. */
    val onSendNow: () -> Unit = {},
    val onRetry: () -> Unit = {},
    /** The way back to the main chat from an earlier one. */
    val onBackToMain: () -> Unit = {},
    val onOpenChat: (String) -> Unit = {},
    val onUndo: () -> Unit = {},
    val onDismissNotice: () -> Unit = {},
    val onNotice: (String) -> Unit = {},
    val onOpenNote: (String) -> Unit = {},
    val onCloseNote: () -> Unit = {},
    val onAskAboutNote: (String) -> Unit = {},
    val onOpenChart: (ChartSpec) -> Unit = {},
    val onOpenTable: (Block.Table) -> Unit = {},
    val onClosePage: () -> Unit = {},
    val onOpenFile: (Attachment) -> Unit = {},
    val onShowPicture: (example.hq.spike.ui.chat.blocks.PictureSource) -> Unit = {},
    val onOpenFileOutside: (Attachment) -> Unit = {},
    val onExportFile: (Attachment, String) -> Unit = { _, _ -> },
    val onRemoveContext: (ContextRef) -> Unit = {},
    val onOpenAdd: () -> Unit = {},
    val onCloseAdd: () -> Unit = {},
    val onPickKind: (ContextRef.Kind) -> Unit = {},
    val onPickerQuery: (String) -> Unit = {},
    val onClosePicker: () -> Unit = {},
    val onChoose: (ContextRef) -> Unit = {},
    val onFiles: (List<Uri>) -> Unit = {},
    val onRetryFile: (String) -> Unit = {},
    val onRemoveFile: (String) -> Unit = {},
    val onLongPress: (String) -> Unit = {},
    val onCloseSheet: () -> Unit = {},
    val onSelectText: (String) -> Unit = {},
    val onRegenerate: (String) -> Unit = {},
    val onEditResend: (String) -> Unit = {},
    val onCancelEdit: () -> Unit = {},
    val onLoadOlder: () -> Unit = {},
    /** The bottom of an old place was reached: the next stretch is added. */
    val onLoadNewer: () -> Unit = {},
    /** Back to the newest messages after a search result opened an old place. */
    val onToLatest: () -> Unit = {},
    val onNoteMenu: (Boolean) -> Unit = {},
    val onTogglePin: () -> Unit = {},
    val onExport: () -> Unit = {},
    val onExportFormat: (ExportFormat) -> Unit = {},
    val onExportClose: () -> Unit = {},
    val onExportAgain: () -> Unit = {},
    /** Answers the offer in the slot above the composer: the reply's id, and Yes, Not now or Later. */
    val onOffer: (String, OfferAnswer) -> Unit = { _, _ -> },
    val onScheduleOffer: (String, Long) -> Unit = { _, _ -> },
    /** "Fewer like this" and "Never show this" on a pill, by HQ's capability id. */
    val onFewer: (String) -> Unit = {},
    val onNever: (String) -> Unit = {},
    /** Opens one helper's details, by its id; the circles over the chat call it. */
    val onOpenSessions: (String) -> Unit = {},
    val onCloseSessions: () -> Unit = {},
    /** Reads the watched agents once, without opening the details: the Helpers pane in Needs you asks for it when it shows. */
    val onRefreshSessions: () -> Unit = {},
    val onStopWatching: (String) -> Unit = {},
    /** Opens or closes a team's sheet, and stops the team, by its id. */
    val onOpenTeam: (String) -> Unit = {},
    val onCloseTeam: () -> Unit = {},
    val onStopTeam: (String) -> Unit = {},
    val onLocalOfferAnswer: (LocalOfferKind, Boolean) -> Unit = { _, _ -> },
    /** Swipe or Reply on a message: the next send answers it. */
    val onReply: (String) -> Unit = {},
    val onCancelReply: () -> Unit = {},
    val onToggleOffRecord: () -> Unit = {},
    /** Stars a message for the Shelf, or takes the star off, by its id. */
    val onStar: (String) -> Unit = {},
    /** "This message" sheet: keep the message as a note in the Vault, or start a task from it. */
    val onSaveToVault: (String) -> Unit = {},
    val onMakeTask: (String) -> Unit = {},
    /** Opens or closes the "What HQ used" sheet of a reply, by its id. */
    val onUsed: (String) -> Unit = {},
    val onCloseUsed: () -> Unit = {},
    /** The Shelf: the starred messages, in the Vault. */
    val onOpenShelf: () -> Unit = {},
    /** A web page HQ read, opened in the browser. */
    val onOpenLink: (String) -> Unit = {},
    /** A question typed on a note's page: the note's path and title, then the words. It goes to the thread in use. */
    val onAskNote: (String, String, String) -> Unit = { _, _, _ -> },
    /** Topics: opens a topic as a page (at a message when one is given), closes it, reads it again after a failure, and pages its messages. */
    val onOpenTopic: OpenTopic = { _, _ -> },
    /** Shows a topic's own chat; the caller also goes to the Topics tab, where it lives. */
    val onTopicChat: (example.hq.spike.data.TopicRef) -> Unit = {},
    /** Sends these ready words as the owner's own message. */
    val onSay: (String) -> Unit = {},
    /** Puts the cursor in the composer: "Continue there" opens a topic and writes into it. */
    val onFocusComposer: () -> Unit = {},
    /** The composer put the cursor in the box for the latest ask, so it is not asked again. */
    val onFocusServed: () -> Unit = {},
    val onCloseTopic: () -> Unit = {},
    val onRetryTopic: () -> Unit = {},
    val onTopicOlder: () -> Unit = {},
    val onTopicNewer: () -> Unit = {},
    /** A group row's sheet of topics, by the row's item id. */
    val onOpenGroup: (String) -> Unit = {},
    val onCloseGroup: () -> Unit = {},
    /** Reads the list of topics again: the Topics screen came up, or its tab was tapped at the top. */
    val onTopicsRefresh: () -> Unit = {},
    /** The words typed on the Topics screen, to find in what was said there. */
    val onTopicsSearch: (String) -> Unit = {},
    /** Undo on the fold line: puts back every fold of this return. */
    val onUndoFolds: () -> Unit = {},
    /** Folding, moving and fixing topics by hand, and HQ's fold suggestion. */
    val topicEdits: TopicEditActions = TopicEditActions(),
)

/** What the owner can do to topics by hand; see [TopicEdits]. */
class TopicEditActions(
    val onStartFold: (String) -> Unit = {},
    val onToggle: (String) -> Unit = {},
    val onCancelPick: () -> Unit = {},
    val onName: (String) -> Unit = {},
    val onClearInto: () -> Unit = {},
    val onFold: () -> Unit = {},
    val onMoveLoose: () -> Unit = {},
    /** Opens the list of topics for a fold, a move or a merge. */
    val onChoose: (ChoosePurpose) -> Unit = {},
    val onCloseChoice: () -> Unit = {},
    val onQuery: (String) -> Unit = {},
    val onChoice: (example.hq.spike.data.Topic) -> Unit = {},
    val onOpenFix: (example.hq.spike.data.TopicRef) -> Unit = {},
    val onCloseFix: () -> Unit = {},
    val onFixStep: (FixStep) -> Unit = {},
    val onFixName: (String) -> Unit = {},
    val onRename: () -> Unit = {},
    val onKeepOpen: () -> Unit = {},
    val onRemove: () -> Unit = {},
    val onMoveOut: (example.hq.spike.data.TopicRef) -> Unit = {},
    val onFoldOffer: (example.hq.spike.data.FoldOffer) -> Unit = {},
    val onDeclineOffer: (example.hq.spike.data.FoldOffer) -> Unit = {},
    /** The edit that would remove messages kept in topics: send it anyway, or leave things as they are. */
    val onDropGo: () -> Unit = {},
    val onDropKeep: () -> Unit = {},
)
