package online.agenthq.keys

import java.io.File
import java.util.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * How well correction does with the words and tables the keyboard ships. The sentences are made up, and the typos
 * come from a simulated thumb, so the figures say whether a change made things better or worse, not what a given
 * person will see. Raise a floor when the figures rise.
 */
class CorrectionQualityTest {
    private fun shipped(name: String) = File("src/main/res/raw/$name.bin").inputStream()
    private val english = English(shipped("pairs_en").use(WordPairs::read), shipped("rare_en").use(RareWords::read))

    private fun fixed(text: String): String? = typedWordBefore(text)?.let { suggest(it, shippedWords, null, english).autoCorrect }

    @Test
    fun aMissedNeighbourKeyIsFixedByWhatCameBefore() {
        for ((typed, meant) in listOf(
            "Could ypu" to "you", "Ypu" to "You", "thank yoy" to "you", "in thw" to "the", "on rhe" to "the", "of tge" to "the",
            "come wirh" to "with", "bread adn" to "and", "tell me waht" to "what", "please chrck" to "check",
        )) assertEquals(typed, meant, fixed(typed))
    }

    @Test
    fun aMissedSpaceBarIsFixedForWordsThatGoTogether() {
        for ((typed, meant) in listOf("couldyou" to "could you", "couldbyou" to "could you", "tellme" to "tell me", "ofvthe" to "of the")) {
            assertEquals(typed, meant, fixed("So $typed"))
        }
    }

    @Test
    fun commonMisspellingsAreFixed() {
        val cases = MISSPELT.split(Regex("\\s+")).filter { ':' in it }.map { it.substringBefore(':') to it.substringAfter(':') }
        val right = cases.count { (typed, meant) -> fixed("so $typed") == meant }
        assertTrue("$right of ${cases.size}", right >= cases.size * 85 / 100)
    }

    @Test
    fun namesJargonAndLocalWordsAreLeftAsTyped() {
        val names = OTHERS.split(Regex("\\s+")).filter { it.isNotEmpty() }
        // Alone, and after the words that most often stand before a name.
        for (lead in listOf("so", "the", "to")) {
            val changed = names.mapNotNull { word -> fixed("$lead $word")?.let { "$word to $it" } }
            assertTrue("after $lead: $changed", changed.size <= names.size / 25)
        }
    }

    @Test
    fun mostSlipsOfASimulatedThumbArePutRightAndFewBecomeAnotherWord() {
        val random = Random(99)
        var slips = 0
        var right = 0
        var wrong = 0
        repeat(4) {
            for (sentence in SENTENCES) {
                val words = sentence.split(' ')
                for ((i, word) in words.withIndex()) {
                    if (word.length < 2) continue
                    val answer = fixed((words.take(i) + slipped(word, random)).joinToString(" "))?.lowercase()
                    slips++
                    if (answer == word) right++ else if (answer != null) wrong++
                }
            }
        }
        val report = "$right fixed and $wrong changed to another word, of $slips"
        assertTrue(report, right >= slips * 55 / 100)
        assertTrue(report, wrong <= slips * 15 / 1000)
    }

    private val places: Map<Char, Pair<Double, Double>> = buildMap {
        "qwertyuiop".forEachIndexed { i, c -> put(c, i.toDouble() to 0.0) }
        "asdfghjkl".forEachIndexed { i, c -> put(c, (i + 0.5) * 10.0 / 9.0 - 0.5 to 1.0) }
        "zxcvbnm".forEachIndexed { i, c -> put(c, i + 1.5 to 2.0) }
    }

    /** The key under a finger that aims for [c] and lands around it. Keys are taller than they are wide. */
    private fun tap(c: Char, random: Random): Char {
        val (x, y) = places.getValue(c)
        val atX = x + random.nextGaussian() * 0.27
        val atY = y + random.nextGaussian() * 0.2
        return places.entries.minByOrNull { (_, p) -> (p.first - atX) * (p.first - atX) + (p.second - atY) * (p.second - atY) * 1.8 }!!.key
    }

    /** [word] typed with at least one mistake: a near miss, a letter left out, doubled or swapped. */
    private fun slipped(word: String, random: Random): String {
        while (true) {
            val out = StringBuilder()
            var i = 0
            while (i < word.length) {
                val c = word[i]
                val dice = random.nextDouble()
                when {
                    dice < 0.010 -> Unit
                    dice < 0.016 && i + 1 < word.length -> out.append(tap(word[++i], random)).append(tap(c, random))
                    dice < 0.020 -> out.append(tap(c, random)).append(tap(c, random))
                    else -> out.append(tap(c, random))
                }
                i++
            }
            if (out.isNotEmpty() && out.toString() != word) return out.toString()
        }
    }
}

private val SENTENCES = listOf(
    "could you check the build and tell me when it is done",
    "can you send me the latest version of the report",
    "would you mind looking at this again before the meeting",
    "did you manage to fix the problem with the screen",
    "i think we should wait until tomorrow morning",
    "let me know what you think about the new design",
    "please remind me to call the supplier after lunch",
    "what time does the office close on friday",
    "i am going to be a bit late because of the rain",
    "thank you so much for your help with this",
    "do you have any idea why the phone keeps restarting",
    "we need to move the meeting to next week",
    "make sure everything is saved before you close it",
    "i want to see how much we spent this month",
    "the battery is running low so i will charge it now",
    "can we talk about this later in the evening",
    "she said the delivery should arrive by the weekend",
    "there are still some things that need to be done",
    "write a short message saying that we have received the payment",
    "how long will it take to finish the whole thing",
    "i was wondering whether you could help me with something",
    "this looks really good but the colours are too bright",
    "open the last file that i was working on yesterday",
    "search for the email from the bank about my account",
    "when you are done please give me a summary",
    "could you please update the list with the new numbers",
    "why is the keyboard still not correcting my words",
    "i will be there in about twenty minutes",
    "put together a plan for the next three months",
    "the team wants to know if we can start on monday",
    "tell them that i have already paid for the order",
    "are you sure this is the right address",
    "we should try a different approach and see what happens",
    "my internet connection has been very slow today",
    "add this to the notes so that we do not forget",
    "how much money is left in the savings account",
    "he asked me to share the document with everyone",
    "i need you to review the changes and merge them",
    "nothing seems to work after the last update",
    "give me three options and recommend the best one",
    "it would be nice to have this ready by tonight",
    "i forgot my password and cannot sign in",
    "schedule a reminder for every morning at seven",
    "what did they say about the price of the machine",
    "this is exactly what i was looking for",
    "do not delete anything without asking me first",
    "the power went off so the computer shut down",
    "explain it to me in simple words",
    "i think there is something wrong with the settings",
    "have you finished the work that i gave you",
)

private const val MISSPELT = """
    definately:definitely seperate:separate accomodate:accommodate occured:occurred untill:until wich:which beleive:believe
    recieve:receive becuase:because goverment:government enviroment:environment neccessary:necessary adress:address begining:beginning
    writting:writing comming:coming tommorow:tomorrow truely:truly arguement:argument independant:independent existance:existence
    appearence:appearance calender:calendar collegue:colleague peice:piece wierd:weird freind:friend thier:their
    sucess:success ocassion:occasion publically:publicly basicly:basically finaly:finally realy:really actualy:actually
    usualy:usually definitly:definitely probaly:probably occassion:occasion whith:with tryed:tried acheive:achieve
    accross:across agressive:aggressive apparant:apparent assasination:assassination beautifull:beautiful buisness:business catagory:category
    cemetary:cemetery changable:changeable commited:committed concious:conscious curiousity:curiosity dilema:dilemma dissapear:disappear
    embarass:embarrass equiptment:equipment experiance:experience familar:familiar foriegn:foreign fourty:forty foward:forward
    gaurd:guard grammer:grammar happend:happened harrass:harass immediatly:immediately interupt:interrupt knowlege:knowledge
    liason:liaison libary:library lisence:license maintainance:maintenance millenium:millennium mispell:misspell noticable:noticeable
    occurence:occurrence paralel:parallel persistant:persistent posession:possession prefered:preferred reccomend:recommend refered:referred
    relevent:relevant religous:religious repitition:repetition rythm:rhythm sieze:seize similiar:similar succesful:successful
    suprise:surprise threshhold:threshold tounge:tongue twelth:twelfth tyrany:tyranny unfortunatly:unfortunately wether:whether
    whereever:wherever welfair:welfare diffrent:different intrest:interest wnat:want taht:that waht:what
    jsut:just
"""

private const val OTHERS = """
    nakato babirye wasswa kato mukasa okello achieng namutebi nsubuga ssemwogerere byaruhanga tumusiime
    ainembabazi kyomuhendo atim akello opio ocen lamwaka apio adong ochieng wanjiku mwangi
    otieno kamau njeri mutua chebet kiprop amina hassan ntinda bukoto kireka namugongo
    kyaliwajjala bweyogerere nansana kawempe wandegeya kabalagala muyenga luzira seeta mukono gyebale ssebo
    nnyabo oli otya bulungi ndi kale mpola nkwagala tugende enkya leero jjo
    sente emmere amazzi ekibiina habari asubuhi jioni kesho leo sana karibu rafiki
    pole haraka chakula maji nyumbani kazi shule kubectl nginx tokio serde sqlite
    vite kotlin gradle axum tauri wasm webpack prisma supabase vercel convex figma
    ollama qwen llama mistral gemma codex lockbox changelog frontmatter backend frontend webhook
    repo refactor linter lol lmao brb idk tbh imo ngl fyi asap
    btw dm ping sync async deploy rebase commit merge momo airtel boda
    matatu rolex posho matooke
"""
