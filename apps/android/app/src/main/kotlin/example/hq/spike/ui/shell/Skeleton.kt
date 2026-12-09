package example.hq.spike.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.Mts

/**
 * What a list shows for the moment between opening it and HQ answering: [count] quiet cards in the shape of the real ones, so the
 * page does not sit blank and then jump. They are still on purpose: no shimmer, so there is nothing to run on a slow GPU and
 * nothing to turn off for someone who has asked for less motion. TalkBack skips them; the screen's own words say what is going on.
 */
@Composable
fun SkeletonCards(count: Int = 3, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(16.dp)
    Column(modifier.fillMaxWidth().clearAndSetSemantics { }.testTag("skeleton"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        repeat(count) {
            Column(
                Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Bar(0.6f, 14)
                Bar(1f, 10)
                Bar(0.8f, 10)
            }
        }
    }
}

@Composable
private fun Bar(share: Float, heightDp: Int) {
    Column(Modifier.fillMaxWidth(share).height(heightDp.dp).clip(RoundedCornerShape(4.dp)).background(Mts.Surface200)) {}
}
