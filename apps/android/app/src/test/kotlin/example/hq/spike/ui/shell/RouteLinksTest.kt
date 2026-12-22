package example.hq.spike.ui.shell

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test

/** Every address in the web's route table opens the same thing on the phone ([ROUTE_LINKS] is generated from it). */
class RouteLinksTest {
    @Test fun everyRowOfTheWebsTableOpensTheSameThing() {
        for ((link, web) in ROUTE_LINKS) {
            val t = Links.parse(link)
            assertNotNull(link, t)
            val first = web.removePrefix("/").substringBefore('/').substringBefore('?')
            val last = web.substringAfterLast('/')
            when {
                "view=" in web -> assertEquals(link, web.substringAfter("view="), t!!.web)
                // Pages the phone has no screen for open the web page inside the app, named in the link.
                link.startsWith("hq://web/") -> assertEquals(link, link.substringAfter("hq://web/"), t!!.web)
                first == "settings" -> assertEquals(link, last, t!!.screen)
                first == "reminders" -> assertEquals(link, "reminders", t!!.screen)
                first == "chat" -> assertEquals(link, Place.Chat to web.removePrefix("/chat").removePrefix("/").substringBefore('?').ifEmpty { null }, t!!.place to t.id)
                first == "notes" -> assertEquals(link, Place.Notes, t!!.place)
                web == "/tasks/away" -> assertEquals(link, Place.Tasks to true, t!!.place to t.away)
                else -> assertEquals(link, first to web.removePrefix("/$first").removePrefix("/").ifEmpty { null }, t!!.place.name.lowercase() to t.id)
            }
        }
    }
}
