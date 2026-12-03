# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t7','empty.ddc')
p.call('author_scene',dict(title='Kitchen',levels=[dict(name='Level 1',elevation=0.0,height=3.5,mode='merge')],rooms=[dict(name='01 Kitchen',level='Level 1',polygon=[[0,0],[8,0],[8,6],[0,6]])]),show=80)
p.call('place_fixtures',dict(title='Hood',level=1,items=[dict(family='Cooker Hood',type='900',at=[3,5.5]),dict(family='Cooker Hood',type='900',at=[5,5.5])]),show=250)
p.call('place_fixtures',dict(title='fan',level=1,items=[dict(family='Pressurisation Fan',type='Stair fan',at=[7,1,3.8])]),show=250)
p.call('route_mep',dict(title='Ext',kind='exhaust_air',level=1,system='Kitchen extract',size_mm=250,friction_pa_m=1,**{'from':{'riser':[7.5,5.5]}},to=['comp:1/Exhaust','comp:2/Exhaust']),show=700)
p.call('route_mep',dict(title='Ext fan',kind='exhaust_air',level=1,system='K2',**{'from':{'port':'comp:3/Outlet'}},to=['comp:1/Exhaust']),show=300)
p.call('elem_describe',{'ref':'mep:1'},show=0); r=p.last['result']; print([(x['name'],x['value']) for x in r['params']][:8] if isinstance(r,dict) and 'params' in r else r)
p.call('elem_set',dict(title='mat',ref='mep:1',name='mep.row.material',value='stainless'),show=350)
