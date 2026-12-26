use hc_tiles::*;
use std::collections::BTreeSet;
struct R(u64);
impl R { fn n(&mut self,a:i32,b:i32)->i32{self.0^=self.0<<13;self.0^=self.0>>7;self.0^=self.0<<17;a+(self.0%((b-a) as u64)) as i32} }
#[test]
fn oracle_with_moves() {
    let mut r = R(0x9E3779B97F4A7C15);
    for _ in 0..3000 {
        let (l,t)=(r.n(-2000,2000), r.n(-2000,2000));
        let w=Rect{left:l,top:t,right:l+r.n(1,300),bottom:t+r.n(1,300)};
        let mut s=TileSet::new(w);
        let mut want=BTreeSet::new();
        let mut mark=|x0:i32,y0:i32,x1:i32,y1:i32| for y in y0.max(w.top)..y1.min(w.bottom){for x in x0.max(w.left)..x1.min(w.right){want.insert((((y-w.top)/32) as u32,((x-w.left)/32) as u32));}};
        for _ in 0..r.n(1,6) {
            let (a,b)=(l+r.n(-150,350), t+r.n(-150,350));
            let d=Rect{left:a,top:b,right:a+r.n(-10,120),bottom:b+r.n(-10,120)};
            if r.n(0,2)==0 { s.add_dirty(d); if d.right>d.left&&d.bottom>d.top {mark(d.left,d.top,d.right,d.bottom);} }
            else { let (sx,sy)=(l+r.n(-150,350), t+r.n(-150,350)); s.add_move(MoveRect{src_x:sx,src_y:sy,dst:d});
                if d.right>d.left&&d.bottom>d.top { mark(d.left,d.top,d.right,d.bottom); mark(sx,sy,sx+d.right-d.left,sy+d.bottom-d.top);} }
        }
        let got:Vec<(u32,u32)>=s.iter().map(|(c,ro)|(ro,c)).collect();
        assert_eq!(got, want.iter().cloned().collect::<Vec<_>>());
        assert_eq!(s.len(), want.len());
        let area:i64=s.regions().iter().map(|q|(q.right-q.left) as i64*(q.bottom-q.top) as i64).sum();
        let tiles:i64=s.iter().map(|(c,ro)|{let q=s.tile_rect(c,ro);(q.right-q.left) as i64*(q.bottom-q.top) as i64}).sum();
        assert_eq!(area,tiles);
    }
}
